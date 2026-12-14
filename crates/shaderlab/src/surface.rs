//! Surface shader expansion: turns a `CGPROGRAM` block with `#pragma surface` into the
//! vertex/fragment passes Unity 2022.3's surface shader generator writes, text for text, so the
//! result compiles to Unity's exact bytecode. Reference: Unity's own expansion of
//! tools/unity-ref/template/Assets/RefShaders/RefSurface.shader
//! (fixtures/unity-ref/shaders/ref-surface.generated.shader); the pass bodies in `surface/*.txt`
//! are that output with the shader-specific parts replaced by `@...@` placeholders.
//!
//! Supported so far: the shape of the reference (Standard lighting, `fullforwardshadows`,
//! optional `addshadow`,
//! optional `#pragma target`, `Input` members `uv_<Texture>`, `surf` writing Emission but not
//! Normal or Occlusion). Anything else is refused, never guessed.

const FORWARD_BASE: &str = include_str!("surface/forward_base.txt");
const FORWARD_ADD: &str = include_str!("surface/forward_add.txt");
const DEFERRED: &str = include_str!("surface/deferred.txt");
const META: &str = include_str!("surface/meta.txt");
const SHADOW_CASTER: &str = include_str!("surface/shadow_caster.txt");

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
    /// `surf` writes `o.Emission` (textual check, like Unity's analysis of the result).
    emission: bool,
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
    if uvs.len() > 1 {
        return Err("more than one Input texcoord not supported yet".into());
    }

    // Writes Unity's analysis would see; refused until a fixture shows the generated code.
    let sig = body
        .find(&format!("void {func}"))
        .ok_or_else(|| format!("surface function {func} not found"))?;
    let params_end = sig + body[sig..].find(')').ok_or("surface function without )")?;
    let out_param = body[sig..params_end]
        .split(',')
        .nth(1)
        .and_then(|p| p.split_whitespace().last())
        .ok_or("surface function without an output parameter")?;
    let writes = |field: &str| body.contains(&format!("{out_param}.{field}"));
    for field in ["Normal", "Occlusion"] {
        if writes(field) {
            return Err(format!(
                "surface function using o.{field} not supported yet"
            ));
        }
    }
    Ok(Surface {
        func: func.clone(),
        lighting: lighting.clone(),
        target,
        uvs,
        emission: writes("Emission"),
        add_shadow,
    })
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
fn analysis(s: &Surface, reads_normal: bool, uvs: &[String]) -> String {
    let yes = |b: bool| if b { "YES" } else { "no" };
    let mut a = String::from("// Surface shader code generated based on:\n");
    for (what, v) in [
        ("writes to per-pixel normal", false),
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
        ("passes tangent-to-world matrix to pixel shader", false),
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

/// Fills a pass body template.
fn fill(template: &str, s: &Surface, snippet: &str, line: usize) -> String {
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
    let packs = s.uvs.len();
    let (mut pack_lines, mut st, mut xform, mut surfin, mut uvinit) = (
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
    );
    for (i, tex) in s.uvs.iter().enumerate() {
        uvinit.push_str(&format!("  surfIN.uv{tex}.x = 1.0;\n"));
        pack_lines.push_str(&format!("  float2 pack{i} : TEXCOORD{i}; // {tex}\n"));
        st.push_str(&format!("float4 {tex}_ST;\n"));
        xform.push_str(&format!(
            "  o.pack{i}.xy = TRANSFORM_TEX(v.texcoord, {tex});\n"
        ));
        surfin.push_str(&format!(
            "  surfIN.uv{tex}.x = 1.0;\n  surfIN.uv{tex} = IN.pack{i}.xy;\n"
        ));
    }
    t = t
        .replace("@PACKS@", &pack_lines)
        .replace("@TEXST@", &st)
        .replace("@XFORM@", &xform)
        .replace("@SURFIN@", &surfin)
        .replace("@UVINIT@", &uvinit);
    for r in (0..10).rev() {
        t = t.replace(&format!("@R{r}@"), &(packs + r).to_string());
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
    reads_normal: bool,
    instancing_variant: bool,
    /// The pass reads the `Input` texcoords (the shadow caster of an opaque shader doesn't).
    uses_uvs: bool,
}

const SHADOW_PASS: PassSpec = PassSpec {
    comment: "shadow caster pass",
    name: "ShadowCaster",
    light_mode: "ShadowCaster",
    state: "\t\tZWrite On ZTest LEqual\n",
    pragmas: "#pragma multi_compile_instancing\n#pragma skip_variants FOG_LINEAR FOG_EXP FOG_EXP2\n#pragma multi_compile_shadowcaster\n",
    template: SHADOW_CASTER,
    reads_normal: false,
    instancing_variant: true,
    uses_uvs: false,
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
        reads_normal: false,
        instancing_variant: true,
        uses_uvs: true,
    },
    PassSpec {
        comment: "forward rendering additive lights pass",
        name: "FORWARD",
        light_mode: "ForwardAdd",
        state: "\t\tZWrite Off Blend One One\n",
        pragmas: "#pragma multi_compile_instancing\n#pragma multi_compile_fog\n#pragma skip_variants INSTANCING_ON\n#pragma multi_compile_fwdadd_fullshadows\n",
        template: FORWARD_ADD,
        reads_normal: false,
        instancing_variant: false,
        uses_uvs: true,
    },
    PassSpec {
        comment: "deferred shading pass",
        name: "DEFERRED",
        light_mode: "Deferred",
        state: "",
        pragmas: "#pragma multi_compile_instancing\n#pragma exclude_renderers nomrt\n#pragma skip_variants FOG_LINEAR FOG_EXP FOG_EXP2\n#pragma multi_compile_prepassfinal\n",
        template: DEFERRED,
        reads_normal: true,
        instancing_variant: true,
        uses_uvs: true,
    },
    PassSpec {
        comment: "meta information extraction pass",
        name: "Meta",
        light_mode: "Meta",
        state: "\t\tCull Off\n",
        pragmas: "#pragma multi_compile_instancing\n#pragma skip_variants FOG_LINEAR FOG_EXP FOG_EXP2\n#pragma shader_feature EDITOR_VISUALIZATION\n\n",
        template: META,
        reads_normal: false,
        instancing_variant: true,
        uses_uvs: true,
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
        for (label, cond) in variants {
            g.push_str(&format!("// -------- variant for: {label}\n#if {cond}\n"));
            let uvs: &[String] = if p.uses_uvs { &s.uvs } else { &[] };
            g.push_str(&analysis(&s, p.reads_normal, uvs));
            g.push_str(&fill(p.template, &s, &snippet, cg_line - 2));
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
    fn comments_out_pragmas() {
        assert_eq!(
            snippet("\n        #pragma surface surf Standard\n  x"),
            "\n        //#pragma surface surf Standard\n  x"
        );
    }
}
