//! Programs for fixed-function passes: ones that say how to light and texture with commands
//! (`Material`, `SetTexture`, `AlphaTest`, ...) instead of code. Direct3D 11 has no such
//! hardware state, so like Unity we write the program the commands describe.
//!
//! Lit passes become `ForwardBase` ones, lit by the main light and the light probes: the
//! per-vertex light list that Unity's own programs read is empty in forward rendering.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::{
    Arg, Pass, ProgramBlock, Property, PropertyKind, Shader, StateCommand, SubShader, TexDim, eq,
};

/// Commands only the generated program reads.
pub const COMMANDS: [&str; 7] = [
    "AlphaTest",
    "BindChannels",
    "Color",
    "ColorMaterial",
    "Material",
    "SeparateSpecular",
    "SetTexture",
];

type Result<T> = std::result::Result<T, String>;

/// Gives every pass without a program the one its commands describe. Passes with commands we
/// can't express stay without.
pub(crate) fn write_programs(shader: &mut Shader) {
    let properties = std::mem::take(&mut shader.properties);
    for sub in &mut shader.subshaders {
        let is_drawn_forward = sub.passes.iter().any(|p| match p {
            Pass::Normal(p) => light_mode(sub, &p.tags).is_none_or(|m| {
                let modes = ["Always", "ForwardBase"];
                modes.iter().any(|f| eq(f, m))
            }),
            _ => false,
        });
        let outer = SubShader {
            tags: sub.tags.clone(),
            state: sub.state.clone(),
            ..SubShader::default()
        };
        for pass in &mut sub.passes {
            let Pass::Normal(pass) = pass else {
                continue;
            };
            if pass.program.is_some() {
                continue;
            }
            let commands: Vec<&StateCommand> = outer.state.iter().chain(&pass.state).collect();
            let Ok(written) = Writer::new(&properties).write(&commands) else {
                continue;
            };
            pass.program = Some(ProgramBlock {
                hlsl: false,
                text: written.text,
                line: 0,
            });
            let becomes_forward = match light_mode(&outer, &pass.tags) {
                None => written.is_lit,
                Some(m) => eq(m, "Vertex") && !is_drawn_forward,
            };
            if becomes_forward {
                pass.tags.retain(|(k, _)| !eq(k, "LightMode"));
                pass.tags.push(("LightMode".into(), "ForwardBase".into()));
            }
        }
    }
    shader.properties = properties;
}

fn light_mode<'t>(sub: &'t SubShader, tags: &'t [(String, String)]) -> Option<&'t str> {
    let mut all = tags.iter().chain(&sub.tags);
    let found = all.find(|(k, _)| eq(k, "LightMode"));
    found.map(|(_, v)| v.as_str())
}

struct Written {
    text: String,
    is_lit: bool,
}

struct Writer<'a> {
    properties: &'a [Property],
    /// Uniforms the program declares: name and type.
    uniforms: BTreeMap<String, &'static str>,
}

/// `Material { ... }`, as expressions.
struct Surface {
    diffuse: String,
    ambient: String,
    specular: Option<String>,
    shininess: String,
    emission: String,
}

/// One `SetTexture`.
struct Stage {
    texture: String,
    /// Expression of the coordinates in the vertex program.
    uv: String,
    rgb: Combine,
    /// `None` when alpha goes the way of the colors.
    alpha: Option<Combine>,
    constant: String,
}

const WHITE: &str = "float4(1, 1, 1, 1)";
const BLACK: &str = "float4(0, 0, 0, 0)";

impl<'a> Writer<'a> {
    fn new(properties: &'a [Property]) -> Self {
        Writer {
            properties,
            uniforms: BTreeMap::new(),
        }
    }

    fn write(mut self, commands: &[&StateCommand]) -> Result<Written> {
        // Later commands (the pass's own) win.
        let last = |name: &str| commands.iter().rev().find(|c| eq(&c.name, name));
        let word = |name: &str| match last(name).map(|c| c.args.as_slice()) {
            Some([Arg::Word(w), ..]) => Some(w.as_str()),
            _ => None,
        };
        let is_lit = word("Lighting").is_some_and(|w| eq(w, "On"));
        let bindings = last("BindChannels").map_or(&[][..], |c| &c.block);
        let vertex_color = word("ColorMaterial").filter(|w| !eq(w, "Off"));
        let flat = match last("Color") {
            Some(c) => Some(self.color(c.args.first())?),
            None => None,
        };
        let binds_color = bindings.iter().any(|b| bound(b, "Color").is_some());
        let color = match flat {
            Some(c) if !binds_color => c,
            _ => "v.color".to_owned(),
        };
        let lighting = match is_lit {
            true => {
                let material = last("Material").map_or(&[][..], |c| &c.block);
                let surface = self.surface(material, vertex_color)?;
                lighting(&surface)
            }
            false => format!("    o.color = {color};\n"),
        };

        let mut stages = Vec::new();
        for c in commands.iter().filter(|c| eq(&c.name, "SetTexture")) {
            let stage = self.stage(c, stages.len(), bindings)?;
            stages.push(stage);
        }
        const MOST_STAGES: usize = 4;
        if stages.len() > MOST_STAGES {
            return Err("more than 4 textures".into());
        }
        let specular_on_top = is_lit && word("SeparateSpecular").is_some_and(|w| eq(w, "On"));
        let mut pixel = String::new();
        for (i, s) in stages.iter().enumerate() {
            let _ = writeln!(
                pixel,
                "    texel = tex2D({}, i.uv{i});\n    constant = {};\n    c = saturate(float4(({}).rgb, ({}).a));",
                s.texture,
                s.constant,
                s.rgb.expression(),
                s.alpha.as_ref().unwrap_or(&s.rgb).expression(),
            );
        }
        if specular_on_top {
            pixel.push_str("    c.rgb += i.specular;\n");
        } else if is_lit {
            pixel.insert_str(0, "    c.rgb += i.specular;\n");
        }
        if let Some(c) = last("AlphaTest") {
            pixel.push_str(&self.alpha_test(&c.args)?);
        }
        let fog = self.fog(last("Fog").map_or(&[][..], |c| &c.block))?;

        let mut text = String::from(
            "\n#pragma vertex vert\n#pragma fragment frag\n#pragma target 3.0\n\
             #pragma multi_compile_instancing\n",
        );
        if fog.is_some() {
            text.push_str("#pragma multi_compile_fog\n");
        }
        text.push_str("#include \"UnityCG.cginc\"\n#include \"UnityLightingCommon.cginc\"\n");
        for (name, kind) in &self.uniforms {
            let _ = writeln!(text, "{kind} {name};");
        }
        text.push_str(
            "struct Input {\n    float4 vertex : POSITION;\n    float3 normal : NORMAL;\n    \
             float4 color : COLOR;\n    float2 uv0 : TEXCOORD0;\n    float2 uv1 : TEXCOORD1;\n    \
             UNITY_VERTEX_INPUT_INSTANCE_ID\n};\n\
             struct Between {\n    float4 pos : SV_POSITION;\n    float4 color : COLOR0;\n    \
             float3 specular : COLOR1;\n",
        );
        for i in 0..stages.len() {
            let _ = writeln!(text, "    float2 uv{i} : TEXCOORD{i};");
        }
        let _ = writeln!(text, "    UNITY_FOG_COORDS({})", stages.len());
        text.push_str(
            "    UNITY_VERTEX_OUTPUT_STEREO\n};\nBetween vert(Input v) {\n    Between o;\n    \
             UNITY_SETUP_INSTANCE_ID(v);\n    UNITY_INITIALIZE_OUTPUT(Between, o);\n    \
             UNITY_INITIALIZE_VERTEX_OUTPUT_STEREO(o);\n    \
             o.pos = UnityObjectToClipPos(v.vertex);\n",
        );
        text.push_str(&lighting);
        for (i, s) in stages.iter().enumerate() {
            let _ = writeln!(text, "    o.uv{i} = {};", s.uv);
        }
        text.push_str(
            "    UNITY_TRANSFER_FOG(o, o.pos);\n    return o;\n}\n\
             float4 frag(Between i) : SV_Target {\n    \
             UNITY_SETUP_STEREO_EYE_INDEX_POST_VERTEX(i);\n    \
             float4 primary = i.color, c = primary, texel, constant;\n",
        );
        text.push_str(&pixel);
        text.push_str(&fog.unwrap_or_default());
        text.push_str("    return c;\n}\n");
        Ok(Written { text, is_lit })
    }

    /// Declares the property and names it.
    fn property(&mut self, name: &str) -> Result<(String, &'static str)> {
        let property = self.properties.iter().find(|p| p.name == name);
        let kind = match property.map(|p| p.kind) {
            Some(PropertyKind::Color | PropertyKind::Vector) | None => "float4",
            Some(PropertyKind::Texture(TexDim::Tex2D)) => "sampler2D",
            Some(PropertyKind::Texture(_)) => {
                return Err(format!("{name} is not a flat texture"));
            }
            Some(_) => "float",
        };
        self.uniforms.insert(name.to_owned(), kind);
        Ok((name.to_owned(), kind))
    }

    fn number(&mut self, a: Option<&Arg>) -> Result<String> {
        match a {
            Some(Arg::Number(n)) => Ok(format!("{n:?}")),
            Some(Arg::Property(p)) => Ok(match self.property(p)? {
                (name, "float") => name,
                (name, _) => format!("{name}.x"),
            }),
            a => Err(format!("expected a number, found {a:?}")),
        }
    }

    /// `(r, g, b)`, `(r, g, b, a)` or `[_Property]`.
    fn color(&mut self, a: Option<&Arg>) -> Result<String> {
        match a {
            Some(Arg::Property(p)) => Ok(match self.property(p)? {
                (name, "float4") => name,
                (name, _) => format!("{name}.xxxx"),
            }),
            Some(Arg::Group(parts)) if matches!(parts.len(), 3 | 4) => {
                let mut all = Vec::with_capacity(4);
                for p in parts {
                    all.push(self.number(Some(p))?);
                }
                all.resize(4, "1".into());
                Ok(format!("float4({})", all.join(", ")))
            }
            a => Err(format!("expected a color, found {a:?}")),
        }
    }

    /// `vertex_color`: what `ColorMaterial` takes from the vertices.
    fn surface(&mut self, block: &[StateCommand], vertex_color: Option<&str>) -> Result<Surface> {
        let mut value = |name: &str| {
            let command = block.iter().find(|c| eq(&c.name, name));
            command.map(|c| self.color(c.args.first())).transpose()
        };
        let diffuse = value("Diffuse")?;
        let ambient = value("Ambient")?.or_else(|| diffuse.clone());
        let mut surface = Surface {
            diffuse: diffuse.unwrap_or_else(|| WHITE.into()),
            ambient: ambient.unwrap_or_else(|| WHITE.into()),
            specular: value("Specular")?,
            emission: value("Emission")?.unwrap_or_else(|| BLACK.into()),
            shininess: match block.iter().find(|c| eq(&c.name, "Shininess")) {
                Some(c) => self.number(c.args.first())?,
                None => "0".into(),
            },
        };
        match vertex_color {
            Some(w) if eq(w, "Emission") => surface.emission = "v.color".into(),
            Some(_) => {
                surface.diffuse = "v.color".into();
                surface.ambient = "v.color".into();
            }
            None => {}
        }
        Ok(surface)
    }

    fn stage(
        &mut self,
        c: &StateCommand,
        index: usize,
        bindings: &[StateCommand],
    ) -> Result<Stage> {
        let (texture, body) = match c.args.as_slice() {
            [Arg::Property(t)] => (t, ""),
            [Arg::Property(t), Arg::Str(body)] => (t, body.as_str()),
            a => return Err(format!("SetTexture {a:?}")),
        };
        self.uniforms.insert(texture.clone(), "sampler2D");
        if self.property(texture)?.1 != "sampler2D" {
            return Err(format!("{texture} is not a texture"));
        }
        let own = format!("texcoord{index}");
        let channel = [own.as_str(), "texcoord"]
            .iter()
            .find_map(|to| bindings.iter().find_map(|b| bound(b, to)));
        let uv = if channel.is_some_and(|c| eq(c, "texcoord1")) {
            "v.uv1"
        } else {
            "v.uv0"
        };
        self.uniforms.insert(format!("{texture}_ST"), "float4");
        let mut stage = Stage {
            uv: format!("TRANSFORM_TEX({uv}, {texture})"),
            texture: texture.clone(),
            rgb: Combine {
                first: Source::named("texture"),
                then: Then::Times(Source::named("previous"), None),
                times: 1,
            },
            alpha: None,
            constant: BLACK.into(),
        };
        let mut tokens = Tokens::new(body);
        while let Some(t) = tokens.next() {
            if eq(t, "constantColor") {
                let color = tokens.color()?;
                stage.constant = self.color(Some(&color))?;
            } else if eq(t, "matrix") {
                let Arg::Property(matrix) = tokens.color()? else {
                    return Err("SetTexture matrix without a property".into());
                };
                stage.uv = format!("mul({matrix}, float4({}, 0, 1)).xy", stage.uv);
                self.uniforms.insert(matrix, "float4x4");
            } else if eq(t, "combine") {
                stage.rgb = tokens.combine()?;
                stage.alpha = match tokens.take(",") {
                    true => Some(tokens.combine()?),
                    false => None,
                };
            } else {
                return Err(format!("SetTexture command {t}"));
            }
        }
        Ok(stage)
    }

    fn alpha_test(&mut self, args: &[Arg]) -> Result<String> {
        let Some(Arg::Word(test)) = args.first() else {
            // The comparison itself can be a property; it then usually lets all pass.
            return Ok(String::new());
        };
        let passes = match test.to_ascii_lowercase().as_str() {
            "off" | "always" => return Ok(String::new()),
            "never" => return Ok("    discard;\n".into()),
            "greater" => ">",
            "gequal" => ">=",
            "less" => "<",
            "lequal" => "<=",
            "equal" => "==",
            "notequal" => "!=",
            other => return Err(format!("AlphaTest {other}")),
        };
        let limit = self.number(args.get(1))?;
        Ok(format!("    if (!(c.a {passes} {limit})) discard;\n"))
    }

    /// The fog of the scene, or in the pass's own color; `None` when it is off.
    fn fog(&mut self, block: &[StateCommand]) -> Result<Option<String>> {
        let find = |name: &str| block.iter().find(|c| eq(&c.name, name));
        if let Some([Arg::Word(w)]) = find("Mode").map(|c| c.args.as_slice())
            && eq(w, "Off")
        {
            return Ok(None);
        }
        Ok(Some(match find("Color") {
            Some(c) => {
                let color = self.color(c.args.first())?;
                format!("    UNITY_APPLY_FOG_COLOR(i.fogCoord, c, {color});\n")
            }
            None => "    UNITY_APPLY_FOG(i.fogCoord, c);\n".into(),
        }))
    }
}

/// What a `Bind "to", from` command connects to `to`.
fn bound<'b>(b: &'b StateCommand, to: &str) -> Option<&'b str> {
    match b.args.as_slice() {
        [Arg::Str(t), Arg::Word(from)] if eq(&b.name, "Bind") && eq(t, to) => Some(from),
        _ => None,
    }
}

fn lighting(s: &Surface) -> String {
    let mut out = format!(
        "    float3 n = UnityObjectToWorldNormal(v.normal);\n    \
         float3 l = normalize(_WorldSpaceLightPos0.xyz + float3(0, 1e-5, 0));\n    \
         float facing = saturate(dot(n, l));\n    \
         float3 around = max(ShadeSH9(float4(n, 1)), 0);\n    \
         o.color.rgb = ({}).rgb + ({}).rgb * around + ({}).rgb * _LightColor0.rgb * facing;\n    \
         o.color.a = ({}).a;\n",
        s.emission, s.ambient, s.diffuse, s.diffuse
    );
    if let Some(specular) = &s.specular {
        let _ = write!(
            out,
            "    float3 h = normalize(l + normalize(WorldSpaceViewDir(v.vertex)));\n    \
             float shine = facing > 0 ? pow(saturate(dot(n, h)), max({} * 128, 1)) : 0;\n    \
             o.specular = ({specular}).rgb * _LightColor0.rgb * shine;\n",
            s.shininess
        );
    }
    out
}

/// What a combiner reads.
struct Source(String);

impl Source {
    fn named(name: &str) -> Self {
        Source(
            match name {
                "texture" => "texel",
                "previous" => "c",
                other => other,
            }
            .into(),
        )
    }
}

/// `combine first ...`.
struct Combine {
    first: Source,
    then: Then,
    times: u32,
}

enum Then {
    Nothing,
    Plus(Source),
    Minus(Source),
    PlusSigned(Source),
    /// Times the first source; then plus the second.
    Times(Source, Option<Box<Then>>),
    /// Between the second source and the first, by the alpha of the first here.
    Lerp(Source, Source),
    Dot(Source),
}

impl Combine {
    fn expression(&self) -> String {
        fn apply(first: &str, then: &Then) -> String {
            match then {
                Then::Nothing => first.to_owned(),
                Then::Plus(s) => format!("{first} + {}", s.0),
                Then::Minus(s) => format!("{first} - {}", s.0),
                Then::PlusSigned(s) => format!("{first} + {} - 0.5", s.0),
                Then::Times(s, None) => format!("{first} * {}", s.0),
                Then::Times(s, Some(more)) => apply(&format!("{first} * {}", s.0), more),
                Then::Lerp(by, other) => format!("lerp({}, {first}, ({}).a)", other.0, by.0),
                Then::Dot(s) => format!("(4 * dot({first}.rgb - 0.5, {}.rgb - 0.5)).xxxx", s.0),
            }
        }
        let value = apply(&self.first.0, &self.then);
        match self.times {
            1 => value,
            n => format!("({value}) * {n}"),
        }
    }
}

/// The words and signs of a `SetTexture` block.
struct Tokens<'a> {
    all: Vec<&'a str>,
    at: usize,
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str) -> Self {
        let mut all = Vec::new();
        for line in text.lines() {
            let mut rest = line.split("//").next().unwrap_or_default().trim_start();
            while let Some(c) = rest.chars().next() {
                let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '.';
                let len = if is_word(c) {
                    rest.find(|c| !is_word(c)).unwrap_or(rest.len())
                } else if rest.starts_with("+-") {
                    2
                } else {
                    c.len_utf8()
                };
                all.push(&rest[..len]);
                rest = rest[len..].trim_start();
            }
        }
        Tokens { all, at: 0 }
    }

    fn next(&mut self) -> Option<&'a str> {
        let t = self.all.get(self.at).copied();
        self.at += 1;
        t
    }

    fn take(&mut self, wanted: &str) -> bool {
        let is_next = self.all.get(self.at).is_some_and(|t| eq(t, wanted));
        self.at += usize::from(is_next);
        is_next
    }

    fn need(&mut self, wanted: &str) -> Result<()> {
        match self.take(wanted) {
            true => Ok(()),
            false => Err(format!("SetTexture: expected {wanted}")),
        }
    }

    /// `(r, g, b, a)` or `[_Property]`.
    fn color(&mut self) -> Result<Arg> {
        if self.take("[") {
            let name = self.next().ok_or("SetTexture: expected a property")?;
            self.need("]")?;
            return Ok(Arg::Property(name.to_owned()));
        }
        self.need("(")?;
        let mut parts = Vec::new();
        while !self.take(")") {
            let negative = self.take("-");
            let t = self.next().ok_or("SetTexture: a ) is missing")?;
            if t == "," {
                continue;
            }
            let n: f32 = t.parse().map_err(|_| format!("SetTexture: number {t}"))?;
            parts.push(Arg::Number(if negative { -n } else { n }));
        }
        Ok(Arg::Group(parts))
    }

    fn source(&mut self) -> Result<Source> {
        let is_inverted = self.take("one");
        if is_inverted {
            self.need("-")?;
        }
        let name = self.next().unwrap_or_default().to_ascii_lowercase();
        if !["texture", "previous", "constant", "primary"].contains(&name.as_str()) {
            return Err(format!("SetTexture: source {name:?}"));
        }
        let mut s = Source::named(&name);
        if self.take("alpha") {
            s.0.push_str(".aaaa");
        }
        if is_inverted {
            s.0 = format!("(1 - {})", s.0);
        }
        Ok(s)
    }

    fn sum(&mut self) -> Result<Option<Then>> {
        Ok(Some(if self.take("+-") {
            Then::PlusSigned(self.source()?)
        } else if self.take("+") {
            Then::Plus(self.source()?)
        } else if self.take("-") {
            Then::Minus(self.source()?)
        } else {
            return Ok(None);
        }))
    }

    fn combine(&mut self) -> Result<Combine> {
        let first = self.source()?;
        let then = if self.take("*") {
            let by = self.source()?;
            Then::Times(by, self.sum()?.map(Box::new))
        } else if self.take("lerp") {
            self.need("(")?;
            let by = self.source()?;
            self.need(")")?;
            Then::Lerp(by, self.source()?)
        } else if self.take("dot3") || self.take("dot3rgba") {
            Then::Dot(self.source()?)
        } else {
            self.sum()?.unwrap_or(Then::Nothing)
        };
        let times = match () {
            () if self.take("double") => 2,
            () if self.take("quad") => 4,
            () => 1,
        };
        Ok(Combine { first, then, times })
    }
}

#[cfg(test)]
mod tests {
    use crate::{NormalPass, Pass, parse};

    fn passes(body: &str) -> Vec<NormalPass> {
        let text = format!(
            "Shader \"T\" {{ Properties {{ _Color (\"C\", Color) = (1,1,1,1)\n\
             _MainTex (\"T\", 2D) = \"white\" {{}}\n_Cube (\"T\", Cube) = \"\" {{}}\n\
             _Cutoff (\"A\", Range(0,1)) = 0.5 }}\nSubShader {{ {body} }} }}"
        );
        let mut shader = parse(&text).unwrap();
        let passes = shader.subshaders.remove(0).passes.into_iter();
        passes
            .filter_map(|p| match p {
                Pass::Normal(p) => Some(p),
                _ => None,
            })
            .collect()
    }

    fn program(body: &str) -> String {
        passes(body).remove(0).program.unwrap().text
    }

    #[test]
    fn combiners_become_arithmetic() {
        let p = program(
            "Pass {\n Lighting Off\n Color [_Color]\n SetTexture [_MainTex] {\n\
             constantColor (1, 0.5, 0) // orange\n\
             combine texture * primary + constant DOUBLE, one - texture alpha\n }\n\
             SetTexture [_MainTex] { combine previous lerp (texture) constant }\n }",
        );
        assert!(p.contains("o.color = _Color;"), "{p}");
        assert!(p.contains("constant = float4(1.0, 0.5, 0.0, 1);"), "{p}");
        let first = "((texel * primary + constant) * 2).rgb, ((1 - texel.aaaa)).a";
        assert!(p.contains(first), "{p}");
        assert!(p.contains("lerp(constant, c, (texel).a)"), "{p}");
    }

    #[test]
    fn state_of_the_subshader_counts() {
        let p = program(
            "AlphaTest Greater [_Cutoff] Fog { Mode Off }\n\
             BindChannels { Bind \"Vertex\", vertex Bind \"texcoord\", texcoord1 }\n\
             Pass { SetTexture [_MainTex] }",
        );
        assert!(p.contains("if (!(c.a > _Cutoff)) discard;"), "{p}");
        assert!(
            !p.contains("multi_compile_fog") && p.contains("v.uv1"),
            "{p}"
        );
        assert!(p.contains("float _Cutoff;"), "{p}");
    }

    #[test]
    fn lit_passes_are_drawn_with_the_main_light() {
        let lit = "Material { Diffuse [_Color] Shininess [_Cutoff] Specular (1,1,1,1) } \
                   Lighting On SetTexture [_MainTex] { combine texture * primary }";
        let mode = |p: &NormalPass| p.tags.first().map(|(_, v)| v.clone());
        let alone = passes(&format!("Pass {{ {lit} }}"));
        assert_eq!(mode(&alone[0]).as_deref(), Some("ForwardBase"));
        let vertex = format!("Pass {{ Tags {{ \"LightMode\"=\"Vertex\" }} {lit} }}");
        assert_eq!(mode(&passes(&vertex)[0]).as_deref(), Some("ForwardBase"));
        let both = passes(&format!("{vertex} Pass {{ {lit} }}"));
        assert_eq!(mode(&both[0]).as_deref(), Some("Vertex"));
    }

    #[test]
    fn what_cannot_be_expressed_stays_without_a_program() {
        let p = passes("Pass { SetTexture [_Cube] { combine texture } }");
        assert_eq!(p[0].program, None);
    }
}
