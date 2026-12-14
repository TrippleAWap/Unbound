//! Surface shader expansion: turns a `CGPROGRAM` block with `#pragma surface` into the
//! vertex/fragment passes Unity 2022.3's surface shader generator writes, text for text, so the
//! result compiles to Unity's exact bytecode. Reference: Unity's own expansion of
//! tools/unity-ref/template/Assets/RefShaders/RefSurface.shader
//! (fixtures/unity-ref/shaders/ref-surface.generated.shader); the pass bodies in `surface/*.txt`
//! are that output with the shader-specific parts replaced by `@...@` placeholders.
//!
//! Supported so far: Standard lighting with `fullforwardshadows` (and optionally `addshadow`),
//! an optional `#pragma target`, `Input` members `uv_<Texture>`, and a straight-line `surf`
//! writing any output but Occlusion. Anything else is refused, never guessed. The templates are
//! extracted by tools/surface-templates/extract.py.

const FORWARD_BASE: &str = include_str!("surface/forward_base.txt");
const FORWARD_ADD: &str = include_str!("surface/forward_add.txt");
const DEFERRED: &str = include_str!("surface/deferred.txt");
const META: &str = include_str!("surface/meta.txt");
const SHADOW_CASTER: &str = include_str!("surface/shadow_caster.txt");
// Variants for a `surf` writing `o.Normal` (tangent-space normal, tSpace interpolators).
const FORWARD_BASE_NORMAL: &str = include_str!("surface/forward_base_normal.txt");
const FORWARD_ADD_NORMAL: &str = include_str!("surface/forward_add_normal.txt");
const DEFERRED_NORMAL: &str = include_str!("surface/deferred_normal.txt");
const META_NORMAL: &str = include_str!("surface/meta_normal.txt");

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
    /// Texcoords each written output field depends on (`Albedo` → {`_MainTex`}).
    field_uvs: HashMap<String, HashSet<String>>,
    /// `surf` writes `o.Emission`.
    emission: bool,
    /// `surf` writes `o.Normal` (a tangent-space per-pixel normal).
    normal: bool,
    /// `addshadow`: generate a shadow caster pass.
    add_shadow: bool,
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
    if lighting != "Standard" {
        return Err(format!(
            "surface lighting model {lighting} not supported yet"
        ));
    }
    let mut add_shadow = false;
    let mut full_forward_shadows = false;
    for o in options {
        match o.as_str() {
            "fullforwardshadows" => full_forward_shadows = true,
            "addshadow" => add_shadow = true,
            _ => return Err(format!("#pragma surface option {o} not supported yet")),
        }
    }
    if !full_forward_shadows {
        return Err("#pragma surface without fullforwardshadows not supported yet".into());
    }

    // `struct Input { ... };`
    let input = body
        .find("struct Input")
        .ok_or("surface shader without struct Input")?;
    let open = input + body[input..].find('{').ok_or("struct Input without {")?;
    let close = open + body[open..].find('}').ok_or("struct Input without }")?;
    let mut uvs = Vec::new();
    for member in body[open + 1..close].split(';') {
        let words: Vec<&str> = member.split_whitespace().collect();
        match words.as_slice() {
            [] => {}
            ["float2", name] if name.starts_with("uv_") => uvs.push(name["uv".len()..].to_string()),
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
    if field_uvs.contains_key("Occlusion") {
        return Err("surface function writing o.Occlusion not supported yet".into());
    }
    let normal = field_uvs.contains_key("Normal");
    if normal && add_shadow {
        return Err("addshadow with a per-pixel normal not supported yet".into());
    }
    Ok(Surface {
        func: func.clone(),
        lighting: lighting.clone(),
        target,
        uvs,
        emission: field_uvs.contains_key("Emission"),
        normal,
        field_uvs,
        add_shadow,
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
fn analysis(s: &Surface, reads_normal: bool, uvs: &[&String]) -> String {
    let yes = |b: bool| if b { "YES" } else { "no" };
    let mut a = String::from("// Surface shader code generated based on:\n");
    for (what, v) in [
        ("writes to per-pixel normal", s.normal),
        ("writes to emission", s.emission),
        ("writes to occlusion", false),
        ("needs world space reflection vector", false),
        ("needs world space normal vector", false),
        ("needs screen space position", false),
        ("needs world space position", false),
        ("needs view direction", false),
        ("needs world space view direction", false),
        ("needs world space position for lighting", true),
        ("needs world space view direction for lighting", true),
        ("needs world space view direction for lightmaps", false),
        ("needs vertex color", false),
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
fn fill(template: &str, s: &Surface, uvs: &[&String], snippet: &str, line: usize) -> String {
    let mut t = template
        .replace("@LINE@", &line.to_string())
        .replace("@SNIPPET@", snippet)
        .replace("@SURF@", &s.func)
        .replace("@SO@", &format!("SurfaceOutput{}", s.lighting))
        .replace("@LM@", &s.lighting)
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
    let mut pack_lines = String::new();
    for (i, p) in packs.iter().enumerate() {
        let names: Vec<&str> = p.iter().map(|s| s.as_str()).collect();
        pack_lines.push_str(&format!(
            "  float{} pack{i} : TEXCOORD{i}; // {}\n",
            2 * p.len(),
            names.join(" ")
        ));
    }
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
        .replace("@PACKS@", &pack_lines)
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
    template: &'static str,
    /// Template for a `surf` writing `o.Normal`, where one exists.
    template_normal: Option<&'static str>,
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
    template: SHADOW_CASTER,
    template_normal: None,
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
        template: FORWARD_BASE,
        template_normal: Some(FORWARD_BASE_NORMAL),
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
        template: FORWARD_ADD,
        template_normal: Some(FORWARD_ADD_NORMAL),
        reads_normal: false,
        instancing_variant: false,
        fields: None,
    },
    PassSpec {
        comment: "deferred shading pass",
        name: "DEFERRED",
        light_mode: "Deferred",
        state: "",
        pragmas: "#pragma multi_compile_instancing\n#pragma exclude_renderers nomrt\n#pragma skip_variants FOG_LINEAR FOG_EXP FOG_EXP2\n#pragma multi_compile_prepassfinal\n",
        template: DEFERRED,
        template_normal: Some(DEFERRED_NORMAL),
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
        template: META,
        template_normal: Some(META_NORMAL),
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
        "\n\t// ------------------------------------------------------------\n\t// Surface shader code generated out of a CGPROGRAM block:\n\t\n\n",
    );
    let mut passes: Vec<&PassSpec> = PASSES.iter().collect();
    if s.add_shadow {
        passes.insert(3, &SHADOW_PASS);
    }
    for p in passes {
        g.push_str(&format!(
            "\t// ---- {}:\n\tPass {{\n\t\tName \"{}\"\n\t\tTags {{ \"LightMode\" = \"{}\" }}\n{}\nCGPROGRAM\n// compile directives\n#pragma vertex vert_surf\n#pragma fragment frag_surf\n{}{}",
            p.comment,
            p.name,
            p.light_mode,
            p.state,
            s.target
                .as_ref()
                .map(|t| format!("#pragma target {t}\n"))
                .unwrap_or_default(),
            p.pragmas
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
        let template = if s.normal {
            p.template_normal
                .ok_or_else(|| format!("{} with a per-pixel normal not supported yet", p.comment))?
        } else {
            p.template
        };
        let uvs: Vec<&String> = s
            .uvs
            .iter()
            .filter(|uv| {
                s.field_uvs.iter().any(|(field, deps)| {
                    deps.contains(*uv) && p.fields.is_none_or(|f| f.contains(&field.as_str()))
                })
            })
            .collect();
        for (label, cond) in variants {
            g.push_str(&format!("// -------- variant for: {label}\n#if {cond}\n"));
            g.push_str(&analysis(&s, p.reads_normal && !s.normal, &uvs));
            g.push_str(&fill(template, &s, &uvs, &snippet, cg_line - 2));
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
