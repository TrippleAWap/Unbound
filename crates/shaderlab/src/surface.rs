//! Surface shader expansion: turns a `CGPROGRAM` block with `#pragma surface` into the
//! vertex/fragment passes Unity 2022.3's surface shader generator writes, text for text, so the
//! result compiles to Unity's exact bytecode. References: Unity's own expansion of the
//! tools/unity-ref/template/Assets/RefShaders/RefSurface*.shader shaders
//! (fixtures/unity-ref/shaders/ref-surface*.generated.shader). The pass bodies in
//! `surface/<model>/*.txt` are that output with the shader-specific parts replaced by `@...@`
//! placeholders, extracted by tools/surface-templates/extract.py.
//!
//! Supported so far: Standard lighting with at most one of a per-pixel normal, `alpha:fade`
//! or `alphatest:<prop>`, plus `addshadow`, Emission/Occlusion writes, and (plain mode only)
//! `Input` vertex color, `worldPos`, `viewDir` and `vertex:<f>`; Lambert lighting without
//! Emission/Normal. Either
//! `fullforwardshadows` or not, an optional `#pragma target`, `Input` texcoords `uv_<Texture>`,
//! and a straight-line `surf`. Anything else is refused, never guessed.

/// Pass body template (`surface/<model>/<pass><mode>.txt`) for a lighting model and mode (`""`,
/// `"_normal"`: per-pixel normal, `"_alpha"`: `alpha:fade`); None where no Unity fixture shows
/// the generated code yet.
fn template(lighting: &str, pass: &str, mode: &str) -> Option<&'static str> {
    macro_rules! t {
        ($dir:literal, $file:literal) => {
            include_str!(concat!("surface/", $dir, "/", $file, ".txt"))
        };
    }
    Some(match (lighting, pass, mode) {
        ("Standard", "forward_base", "") => t!("standard", "forward_base"),
        ("Standard", "forward_add", "") => t!("standard", "forward_add"),
        ("Standard", "deferred", "") => t!("standard", "deferred"),
        ("Standard", "shadow_caster", "") => t!("standard", "shadow_caster"),
        ("Standard", "meta", "") => t!("standard", "meta"),
        ("Standard", "forward_base", "_normal") => t!("standard", "forward_base_normal"),
        ("Standard", "forward_add", "_normal") => t!("standard", "forward_add_normal"),
        ("Standard", "deferred", "_normal") => t!("standard", "deferred_normal"),
        ("Standard", "meta", "_normal") => t!("standard", "meta_normal"),
        ("Standard", "forward_base", "_cutout") => t!("standard", "forward_base_cutout"),
        ("Standard", "forward_add", "_cutout") => t!("standard", "forward_add_cutout"),
        ("Standard", "deferred", "_cutout") => t!("standard", "deferred_cutout"),
        ("Standard", "shadow_caster", "_cutout") => t!("standard", "shadow_caster_cutout"),
        ("Standard", "meta", "_cutout") => t!("standard", "meta_cutout"),
        // Same body as without a normal (Ref/SurfaceNormalShadow).
        ("Standard", "shadow_caster", "_normal") => t!("standard", "shadow_caster"),
        ("Standard", "forward_base", "_alpha") => t!("standard", "forward_base_alpha"),
        ("Standard", "forward_add", "_alpha") => t!("standard", "forward_add_alpha"),
        ("Standard", "meta", "_alpha") => t!("standard", "meta"),
        ("Lambert", "forward_base", "") => t!("lambert", "forward_base"),
        ("Lambert", "forward_add", "") => t!("lambert", "forward_add"),
        ("Lambert", "deferred", "") => t!("lambert", "deferred"),
        ("Lambert", "meta", "") => t!("lambert", "meta"),
        _ => return None,
    })
}

use std::collections::{HashMap, HashSet};

/// Expands every surface program in a `.shader` text; text without one is returned unchanged.
pub fn expand(text: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    let mut line = 1;
    while let Some(start) = rest.find("CGPROGRAM") {
        let body_start = start + "CGPROGRAM".len();
        let end = rest[body_start..]
            .find("ENDCG")
            .map(|i| body_start + i)
            .ok_or("CGPROGRAM without ENDCG")?;
        let body = &rest[body_start..end];
        let cg_line = line + rest[..start].matches('\n').count();
        let end_line = cg_line + rest[start..end].matches('\n').count();
        out.push_str(&rest[..start]);
        if body
            .lines()
            .any(|l| l.trim_start().starts_with("#pragma surface"))
        {
            if text.contains("CGINCLUDE") {
                return Err("surface shader with CGINCLUDE not supported yet".into());
            }
            out.push_str(&generate(body, cg_line, end_line)?);
        } else {
            out.push_str(&rest[start..end + "ENDCG".len()]);
        }
        line = end_line;
        rest = &rest[end + "ENDCG".len()..];
    }
    out.push_str(rest);
    Ok(out)
}

/// What the generator needs to know about the surface program.
struct Surface {
    /// Surface function name.
    func: String,
    /// Lighting model (`Standard` → `LightingStandard`, `SurfaceOutputStandard`).
    lighting: String,
    /// `#pragma target` as written, if any.
    target: Option<String>,
    /// `Input` members `uv<Texture>` (`uv_MainTex`: `_MainTex`), in declaration order.
    uvs: Vec<String>,
    /// Other `Input` members in declaration order: `color` (`float4 color : COLOR`),
    /// `worldPos` (`float3`), `viewDir` (`float3`).
    members: Vec<String>,
    /// Texcoords each written output field depends on (`Albedo` → {`_MainTex`}).
    field_uvs: HashMap<String, HashSet<String>>,
    /// `surf` writes `o.Emission`.
    emission: bool,
    /// `surf` writes `o.Normal` (a tangent-space per-pixel normal).
    normal: bool,
    /// `addshadow`: generate a shadow caster pass.
    add_shadow: bool,
    /// `fullforwardshadows`: forward add lights get shadows (`multi_compile_fwdadd_fullshadows`).
    full_forward_shadows: bool,
    /// `alpha:fade`: blended forward passes only.
    alpha: bool,
    /// `alphatest:<property>`: every pass clips at that cutoff and reads Alpha.
    cutoff: Option<String>,
    /// `vertex:<function>`: a vertex modifier `void f(inout appdata_full v)` called first in
    /// every vertex shader.
    vertex: Option<String>,
}

fn parse_surface(body: &str) -> Result<Surface, String> {
    let mut directive = None;
    let mut target = None;
    for l in body.lines() {
        let t = l.trim_start();
        let Some(p) = t.strip_prefix("#pragma") else {
            continue;
        };
        let words: Vec<&str> = p.split_whitespace().collect();
        match words.as_slice() {
            ["surface", rest @ ..] => {
                directive = Some(rest.iter().map(|s| s.to_string()).collect::<Vec<_>>())
            }
            ["target", t] => target = Some(t.to_string()),
            _ => return Err(format!("surface shader: `{}` not supported yet", t.trim())),
        }
    }
    let d = directive.ok_or("no #pragma surface")?;
    let [func, lighting, options @ ..] = d.as_slice() else {
        return Err("#pragma surface needs a function and a lighting model".into());
    };
    if !matches!(lighting.as_str(), "Standard" | "Lambert") {
        return Err(format!(
            "surface lighting model {lighting} not supported yet"
        ));
    }
    let mut add_shadow = false;
    let mut alpha = false;
    let mut cutoff = None;
    let mut vertex = None;
    let mut full_forward_shadows = false;
    for o in options {
        match o.as_str() {
            "fullforwardshadows" => full_forward_shadows = true,
            "addshadow" => add_shadow = true,
            "alpha:fade" => alpha = true,
            o if o.starts_with("vertex:") => vertex = Some(o["vertex:".len()..].to_string()),
            o if o.starts_with("alphatest:") => cutoff = Some(o["alphatest:".len()..].to_string()),
            _ => return Err(format!("#pragma surface option {o} not supported yet")),
        }
    }

    // `struct Input { ... };`
    let input = body
        .find("struct Input")
        .ok_or("surface shader without struct Input")?;
    let open = input + body[input..].find('{').ok_or("struct Input without {")?;
    let close = open + body[open..].find('}').ok_or("struct Input without }")?;
    let mut uvs = Vec::new();
    let mut members: Vec<String> = Vec::new();
    for member in body[open + 1..close].split(';') {
        let words: Vec<&str> = member.split_whitespace().collect();
        match words.as_slice() {
            [] => {}
            ["float2", name] if name.starts_with("uv_") => {
                // Unity initialises texcoords first; a texcoord after another member would
                // need a fixture.
                if !members.is_empty() {
                    return Err("Input texcoord after another member not supported yet".into());
                }
                uvs.push(name["uv".len()..].to_string())
            }
            ["float4", "color", ":", "COLOR"] => members.push("color".into()),
            ["float3", m @ ("worldPos" | "viewDir")] => members.push(m.to_string()),
            _ => {
                return Err(format!(
                    "Input member `{}` not supported yet",
                    member.trim()
                ));
            }
        }
    }

    let sig = body
        .find(&format!("void {func}"))
        .ok_or_else(|| format!("surface function {func} not found"))?;
    let params_end = sig + body[sig..].find(')').ok_or("surface function without )")?;
    let params: Vec<&str> = body[sig..params_end].split(',').collect();
    let param = |i: usize| {
        params
            .get(i)
            .and_then(|p| p.split_whitespace().last())
            .ok_or("surface function needs (Input, inout output) parameters")
    };
    let (in_param, out_param) = (param(0)?, param(1)?);
    let open = params_end
        + body[params_end..]
            .find('{')
            .ok_or("surface function without {")?;
    let close = matching_brace(body, open).ok_or("surface function without closing }")?;
    let field_uvs = field_uvs(&body[open + 1..close], in_param, out_param)?;
    let normal = field_uvs.contains_key("Normal");
    if let Some(v) = &vertex {
        let sig = body
            .find(&format!("void {v}"))
            .ok_or_else(|| format!("vertex modifier {v} not found"))?;
        let close = sig + body[sig..].find(')').ok_or("vertex modifier without )")?;
        if body[sig..close].contains(',') {
            return Err(format!(
                "vertex modifier {v} with an Input output not supported yet"
            ));
        }
    }
    if lighting == "Lambert" && field_uvs.keys().any(|f| f == "Emission" || f == "Normal") {
        return Err("Lambert surface writing Emission or Normal not supported yet".into());
    }
    Ok(Surface {
        func: func.clone(),
        lighting: lighting.clone(),
        target,
        uvs,
        members,
        emission: field_uvs.contains_key("Emission"),
        normal,
        field_uvs,
        add_shadow,
        full_forward_shadows,
        alpha,
        cutoff,
        vertex,
    })
}

/// Index of the `}` closing the `{` at `open`.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in text[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

/// For each output field `surf` writes, the texcoords (texture names) its value depends on,
/// following local variables. Straight-line assignments only; anything else is refused.
fn field_uvs(
    func_body: &str,
    in_param: &str,
    out_param: &str,
) -> Result<HashMap<String, HashSet<String>>, String> {
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    };
    let mut locals: HashMap<String, HashSet<String>> = HashMap::new();
    let mut fields: HashMap<String, HashSet<String>> = HashMap::new();
    let uv_prefix = format!("{in_param}.uv");
    let member_of = |w: &str| -> Option<String> {
        let rest = w.strip_prefix(in_param)?.strip_prefix('.')?;
        let m = rest.split('.').next().unwrap_or(rest);
        (!m.starts_with("uv")).then(|| m.to_string())
    };
    for stmt in func_body
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if words(stmt).iter().any(|w| {
            matches!(
                w.as_str(),
                "if" | "else" | "for" | "while" | "do" | "switch" | "return"
            )
        }) || stmt.contains('{')
        {
            return Err(format!(
                "surface function statement `{stmt}` not supported yet"
            ));
        }
        let eq = stmt
            .char_indices()
            .find(|&(i, c)| {
                c == '='
                    && !stmt[i + 1..].starts_with('=')
                    && !matches!(stmt[..i].chars().last(), Some('=' | '!' | '<' | '>'))
            })
            .map(|(i, _)| i)
            .ok_or_else(|| format!("surface function statement `{stmt}` not supported yet"))?;
        let lhs = stmt[..eq].trim_end_matches(['+', '-', '*', '/']);
        let mut deps = HashSet::new();
        for w in words(&stmt[eq + 1..]) {
            if let Some(uv) = w.strip_prefix(&uv_prefix) {
                deps.insert(uv.split('.').next().unwrap_or(uv).to_string());
            } else if let Some(m) = member_of(&w) {
                deps.insert(m);
            } else if let Some(d) = locals.get(w.split('.').next().unwrap_or(&w)) {
                deps.extend(d.iter().cloned());
            }
        }
        let target = words(lhs)
            .pop()
            .ok_or_else(|| format!("surface function statement `{stmt}` not supported yet"))?;
        let mut parts = target.split('.');
        let base = parts.next().unwrap_or_default();
        if base == out_param {
            let field = parts
                .next()
                .ok_or("assignment to the whole surface output")?;
            fields.entry(field.to_string()).or_default().extend(deps);
        } else {
            locals.entry(base.to_string()).or_default().extend(deps);
        }
    }
    Ok(fields)
}

/// The program text with each `#pragma` commented out the way Unity does (`//#pragma`).
fn snippet(body: &str) -> String {
    body.split('\n')
        .map(|l| {
            let indent = l.len() - l.trim_start().len();
            if l.trim_start().starts_with("#pragma") {
                format!("{}//{}", &l[..indent], &l[indent..])
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The analysis summary Unity writes ahead of each variant.
/// `used`: the non-texcoord `Input` members this pass reads.
fn analysis(s: &Surface, reads_normal: bool, uvs: &[&String], used: &[&str]) -> String {
    let uses = |m: &str| used.contains(&m);
    let yes = |b: bool| if b { "YES" } else { "no" };
    let mut a = String::from("// Surface shader code generated based on:\n");
    if let Some(v) = &s.vertex {
        a.push_str(&format!("// vertex modifier: '{v}'\n"));
    }
    for (what, v) in [
        ("writes to per-pixel normal", s.normal),
        ("writes to emission", s.emission),
        ("writes to occlusion", s.field_uvs.contains_key("Occlusion")),
        ("needs world space reflection vector", false),
        ("needs world space normal vector", false),
        ("needs screen space position", false),
        ("needs world space position", uses("worldPos")),
        ("needs view direction", uses("viewDir")),
        ("needs world space view direction", false),
        ("needs world space position for lighting", true),
        (
            "needs world space view direction for lighting",
            s.lighting == "Standard",
        ),
        ("needs world space view direction for lightmaps", false),
        ("needs vertex color", uses("color")),
        ("needs VFACE", false),
        ("needs SV_IsFrontFace", false),
        ("passes tangent-to-world matrix to pixel shader", s.normal),
        ("reads from normal", reads_normal),
    ] {
        a.push_str(&format!("// {what}: {}\n", yes(v)));
    }
    a.push_str(&format!("// {} texcoords actually used\n", uvs.len()));
    for t in uvs {
        a.push_str(&format!("//   float2 {t}\n"));
    }
    a
}

/// Fills a pass body template; `uvs`: the texcoords this pass reads.
fn fill(
    template: &str,
    pass: &str,
    s: &Surface,
    uvs: &[&String],
    used: &[&str],
    snippet: &str,
    line: usize,
) -> String {
    let color = used.contains(&"color");
    let if_color = |text: &'static str| if color { text } else { "" };
    let init: String = s
        .members
        .iter()
        .map(|m| format!("  surfIN.{m}.x = 1.0;\n"))
        .collect();
    // Computed values first (Ref/SurfaceWorldPos), then the copies in declaration order.
    let mut unpack = String::new();
    if used.contains(&"viewDir") {
        unpack.push_str(match pass {
            "deferred" => "  fixed3 viewDir = normalize(IN.viewDir);\n",
            "meta" => "  float3 worldViewDir = normalize(UnityWorldSpaceViewDir(worldPos));\n  fixed3 viewDir = worldViewDir;\n",
            _ => "  fixed3 viewDir = worldViewDir;\n",
        });
    }
    for m in s.members.iter().filter(|m| used.contains(&m.as_str())) {
        unpack.push_str(&match m.as_str() {
            "color" => "  surfIN.color = IN.color;\n".to_string(),
            m => format!("  surfIN.{m} = {m};\n"),
        });
    }
    let mut t = template
        .replace("@COLORDECL@", if_color("  fixed4 color : COLOR0;\n"))
        .replace("@COLORVERT@", if_color("  o.color = v.color;\n"))
        .replace("@INPUTIN@", &unpack)
        .replace("@INPUTINIT@", &init)
        .replace("@LINE@", &line.to_string())
        .replace("@SNIPPET@", snippet)
        .replace("@SURF@", &s.func)
        .replace(
            "@EMISSION@",
            if s.emission {
                "  c.rgb += o.Emission;\n"
            } else {
                ""
            },
        );
    // Two float2 texcoords per float4 interpolator, in Input order.
    let packs: Vec<&[&String]> = uvs.chunks(2).collect();
    let swizzle = |i: usize| if i.is_multiple_of(2) { "xy" } else { "zw" };
    // `@PACKS@` from TEXCOORD0, `@PACKS1@` from TEXCOORD1 (shadow caster).
    let pack_lines = |base: usize| -> String {
        packs
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let names: Vec<&str> = p.iter().map(|s| s.as_str()).collect();
                format!(
                    "  float{} pack{i} : TEXCOORD{}; // {}\n",
                    2 * p.len(),
                    base + i,
                    names.join(" ")
                )
            })
            .collect()
    };
    let (mut st, mut xform, mut surfin) = (String::new(), String::new(), String::new());
    for (i, tex) in uvs.iter().enumerate() {
        st.push_str(&format!("float4 {tex}_ST;\n"));
        xform.push_str(&format!(
            "  o.pack{}.{} = TRANSFORM_TEX(v.texcoord, {tex});\n",
            i / 2,
            swizzle(i)
        ));
        surfin.push_str(&format!(
            "  surfIN.uv{tex} = IN.pack{}.{};\n",
            i / 2,
            swizzle(i)
        ));
    }
    let uvinit: String = s
        .uvs
        .iter()
        .map(|tex| format!("  surfIN.uv{tex}.x = 1.0;\n"))
        .collect();
    t = t
        .replace("@PACKS@", &pack_lines(0))
        .replace("@PACKS1@", &pack_lines(1))
        .replace("@CUTOFF@", s.cutoff.as_deref().unwrap_or_default())
        .replace("@TEXST@", &st)
        .replace("@XFORM@", &xform)
        .replace("@SURFIN@", &surfin)
        .replace("@UVINIT@", &uvinit);
    for r in (0..10).rev() {
        t = t.replace(&format!("@R{r}@"), &(packs.len() + r).to_string());
    }
    t
}

/// One generated pass: header, compile directives, then one copy of the body per instancing
/// variant.
struct PassSpec {
    comment: &'static str,
    name: &'static str,
    light_mode: &'static str,
    state: &'static str,
    pragmas: &'static str,
    /// Template name, see [`template`].
    template: &'static str,
    /// Without a per-pixel normal, the pass reads the interpolated world normal.
    reads_normal: bool,
    instancing_variant: bool,
    /// Output fields the pass consumes (None: all); decides which texcoords it reads.
    fields: Option<&'static [&'static str]>,
}

const SHADOW_PASS: PassSpec = PassSpec {
    comment: "shadow caster pass",
    name: "ShadowCaster",
    light_mode: "ShadowCaster",
    state: "\t\tZWrite On ZTest LEqual\n",
    pragmas: "#pragma multi_compile_instancing\n#pragma skip_variants FOG_LINEAR FOG_EXP FOG_EXP2\n#pragma multi_compile_shadowcaster\n",
    template: "shadow_caster",
    reads_normal: false,
    instancing_variant: true,
    // Opaque: no alpha test, so no output matters.
    fields: Some(&[]),
};

/// Forward base, forward add, deferred, meta.
const PASSES: [PassSpec; 4] = [
    PassSpec {
        comment: "forward rendering base pass",
        name: "FORWARD",
        light_mode: "ForwardBase",
        state: "",
        pragmas: "#pragma multi_compile_instancing\n#pragma multi_compile_fog\n#pragma multi_compile_fwdbase\n",
        template: "forward_base",
        reads_normal: false,
        instancing_variant: true,
        fields: None,
    },
    PassSpec {
        comment: "forward rendering additive lights pass",
        name: "FORWARD",
        light_mode: "ForwardAdd",
        state: "\t\tZWrite Off Blend One One\n",
        pragmas: "#pragma multi_compile_instancing\n#pragma multi_compile_fog\n#pragma skip_variants INSTANCING_ON\n#pragma multi_compile_fwdadd_fullshadows\n",
        template: "forward_add",
        reads_normal: false,
        instancing_variant: false,
        // Additive lights ignore Emission (Ref/SurfaceWorldPos: no view direction here).
        fields: Some(&[
            "Albedo",
            "Normal",
            "Specular",
            "Gloss",
            "Metallic",
            "Smoothness",
            "Occlusion",
            "Alpha",
        ]),
    },
    PassSpec {
        comment: "deferred shading pass",
        name: "DEFERRED",
        light_mode: "Deferred",
        state: "",
        pragmas: "#pragma multi_compile_instancing\n#pragma exclude_renderers nomrt\n#pragma skip_variants FOG_LINEAR FOG_EXP FOG_EXP2\n#pragma multi_compile_prepassfinal\n",
        template: "deferred",
        reads_normal: true,
        instancing_variant: true,
        fields: None,
    },
    PassSpec {
        comment: "meta information extraction pass",
        name: "Meta",
        light_mode: "Meta",
        state: "\t\tCull Off\n",
        pragmas: "#pragma multi_compile_instancing\n#pragma skip_variants FOG_LINEAR FOG_EXP FOG_EXP2\n#pragma shader_feature EDITOR_VISUALIZATION\n\n",
        template: "meta",
        reads_normal: false,
        instancing_variant: true,
        fields: Some(&["Albedo", "Emission"]),
    },
];

/// The generated passes replacing `CGPROGRAM` + `body` + `ENDCG` (`cg_line`/`end_line`: their
/// 1-based lines in the original text).
fn generate(body: &str, cg_line: usize, end_line: usize) -> Result<String, String> {
    let s = parse_surface(body)?;
    let snippet = snippet(body);
    let mut g = String::from(
        "\n\t// ------------------------------------------------------------\n\t// Surface shader code generated out of a CGPROGRAM block:\n",
    );
    if s.alpha {
        g.push_str("\tZWrite Off ColorMask RGB\n");
    }
    g.push_str("\t\n\n");
    let mode = match (s.normal, s.alpha, s.cutoff.is_some()) {
        (false, false, false) => "",
        (true, false, false) => "_normal",
        (false, true, false) => "_alpha",
        (false, false, true) => "_cutout",
        _ => {
            return Err(
                "combining a per-pixel normal, alpha:fade and alphatest not supported yet".into(),
            );
        }
    };
    let mut passes: Vec<&PassSpec> = PASSES
        .iter()
        .filter(|p| !(s.alpha && p.template == "deferred"))
        .collect();
    if s.add_shadow {
        passes.insert(3, &SHADOW_PASS);
    }
    for p in passes {
        let (mut state, mut pragmas) = (p.state.to_string(), p.pragmas.to_string());
        if !s.full_forward_shadows {
            pragmas = pragmas.replace("fwdadd_fullshadows", "fwdadd");
        }
        if s.cutoff.is_some() && p.template.starts_with("forward") {
            state.push_str("\t\tColorMask RGB\n");
        }
        if s.alpha {
            match p.template {
                "forward_base" => state = "\t\tBlend SrcAlpha OneMinusSrcAlpha\n".into(),
                "forward_add" => state.push_str("\t\tBlend SrcAlpha One\n"),
                _ => {}
            }
            for set in ["fwdbase", "fwdadd_fullshadows", "fwdadd"] {
                let line = format!("#pragma multi_compile_{set}\n");
                if pragmas.contains(&line) {
                    let alpha_set = if set == "fwdbase" {
                        "fwdbasealpha"
                    } else {
                        set
                    };
                    pragmas = pragmas.replace(
                        &line,
                        &format!("#pragma multi_compile_{alpha_set} noshadow\n"),
                    );
                    break;
                }
            }
        }
        g.push_str(&format!(
            "\t// ---- {}:\n\tPass {{\n\t\tName \"{}\"\n\t\tTags {{ \"LightMode\" = \"{}\" }}\n{}\nCGPROGRAM\n// compile directives\n#pragma vertex vert_surf\n#pragma fragment frag_surf\n{}{}",
            p.comment,
            p.name,
            p.light_mode,
            state,
            s.target
                .as_ref()
                .map(|t| format!("#pragma target {t}\n"))
                .unwrap_or_default(),
            pragmas
        ));
        g.push_str(
            "#include \"HLSLSupport.cginc\"\n#define UNITY_INSTANCED_LOD_FADE\n#define UNITY_INSTANCED_SH\n#define UNITY_INSTANCED_LIGHTMAPSTS\n#define UNITY_INSTANCED_RENDERER_BOUNDS\n#include \"UnityShaderVariables.cginc\"\n#include \"UnityShaderUtilities.cginc\"\n",
        );
        let variants: &[(&str, &str)] = if p.instancing_variant {
            &[
                (
                    "<when no other keywords are defined>",
                    "!defined(INSTANCING_ON)",
                ),
                ("INSTANCING_ON ", "defined(INSTANCING_ON)"),
            ]
        } else {
            &[(
                "<when no other keywords are defined>",
                "!defined(INSTANCING_ON)",
            )]
        };
        if s.vertex.is_some() && (s.lighting != "Standard" || !mode.is_empty()) {
            return Err(format!(
                "vertex modifier with {} lighting (mode {mode:?}) not supported yet",
                s.lighting
            ));
        }
        let mut template: std::borrow::Cow<str> = template(&s.lighting, p.template, mode)
            .ok_or_else(|| {
                format!(
                    "{} for {} lighting (mode {mode:?}) not supported yet",
                    p.comment, s.lighting
                )
            })?
            .into();
        // Whether this pass reads an Input member (texcoord texture name, or another member).
        let reads = |member: &str| {
            s.field_uvs.iter().any(|(field, deps)| {
                deps.contains(member)
                    && (p.fields.is_none_or(|f| f.contains(&field.as_str()))
                        || (s.cutoff.is_some() && field == "Alpha"))
            })
        };
        let uvs: Vec<&String> = s.uvs.iter().filter(|uv| reads(uv)).collect();
        let used: Vec<&str> = s
            .members
            .iter()
            .map(String::as_str)
            .filter(|m| reads(m))
            .collect();
        // Placeholders exist in the plain Standard templates only; the shadow caster's unpack
        // has no fixture yet.
        if !s.members.is_empty()
            && (!template.contains("@INPUTINIT@")
                || (!used.is_empty() && !template.contains("@INPUTIN@")))
        {
            return Err(format!(
                "Input {:?} in the {} for {} lighting (mode {mode:?}) not supported yet",
                s.members, p.comment, s.lighting
            ));
        }
        if used.contains(&"viewDir") && p.template == "deferred" {
            // The view direction interpolator is then always present (Ref/SurfaceViewDirAlbedo).
            template = template
                .replacen(
                    "#ifndef DIRLIGHTMAP_OFF\n  float3 viewDir",
                    "  float3 viewDir",
                    1,
                )
                .replacen("TEXCOORD@R2@;\n#endif\n", "TEXCOORD@R2@;\n", 1)
                .replacen(
                    "  #ifndef DIRLIGHTMAP_OFF\n  o.viewDir = viewDirForLight;\n  #endif\n",
                    "  o.viewDir = viewDirForLight;\n",
                    1,
                )
                .into();
        }
        for (label, cond) in variants {
            g.push_str(&format!("// -------- variant for: {label}\n#if {cond}\n"));
            g.push_str(&analysis(&s, p.reads_normal && !s.normal, &uvs, &used));
            if s.alpha && p.template.starts_with("forward") {
                g.push_str("#define _ALPHABLEND_ON 1\n");
            }
            let mut body = fill(
                &template,
                p.template,
                &s,
                &uvs,
                &used,
                &snippet,
                cg_line - 2,
            );
            if let Some(v) = &s.vertex {
                // Every template has this line once, in the vertex shader.
                const AT: &str = "  UNITY_INITIALIZE_VERTEX_OUTPUT_STEREO(o);\n";
                body = body.replacen(AT, &format!("{AT}  {v} (v);\n"), 1);
            }
            g.push_str(&body);
            g.push_str("\n\n#endif\n\n");
        }
        g.push_str("\nENDCG\n\n}\n\n");
    }
    g.push_str(&format!(
        "\t// ---- end of surface shader generated code\n\n#LINE {end_line}\n"
    ));
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_plain_programs_alone() {
        let t = "Shader \"x\" { SubShader { Pass { CGPROGRAM\n#pragma vertex v\nENDCG } } }";
        assert_eq!(expand(t).unwrap(), t);
    }

    #[test]
    fn tracks_texcoords_through_locals() {
        let f = field_uvs(
            "fixed4 c = tex2D(_A, IN.uv_A) * _Color;\n o.Albedo = c.rgb;\n o.Normal = UnpackNormal(tex2D(_B, IN.uv_B));\n o.Alpha = 1;",
            "IN",
            "o",
        )
        .unwrap();
        let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        assert_eq!(f["Albedo"], set(&["_A"]));
        assert_eq!(f["Normal"], set(&["_B"]));
        assert_eq!(f["Alpha"], set(&[]));
        assert!(field_uvs("if (x) o.Albedo = 1;", "IN", "o").is_err());
    }

    #[test]
    fn comments_out_pragmas() {
        assert_eq!(
            snippet("\n        #pragma surface surf Standard\n  x"),
            "\n        //#pragma surface surf Standard\n  x"
        );
    }
}
