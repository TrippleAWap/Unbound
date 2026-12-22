//! Shader files by name: what `Fallback "..."` and `UsePass "..."` refer to.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use shaderlab::{Pass, Shader};

/// `.shader` files by the name they declare.
#[derive(Debug, Clone, Default)]
pub struct ShaderLibrary {
    files: HashMap<String, PathBuf>,
}

impl ShaderLibrary {
    /// Adds a file; the first one of a name wins.
    pub fn insert(&mut self, text: &str, file: PathBuf) {
        if let Some(name) = shader_name(text) {
            self.files.entry(name).or_insert(file);
        }
    }

    /// Adds every `.shader` under `dir`.
    pub fn index(&mut self, dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                self.index(&p);
            } else if p.extension().is_some_and(|x| x == "shader")
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                self.insert(&text, p);
            }
        }
    }

    /// The file of the shader `name`; old names without `Legacy Shaders/` are found too.
    pub fn get(&self, name: &str) -> Option<&Path> {
        self.files
            .get(name)
            .or_else(|| self.files.get(&format!("Legacy Shaders/{name}")))
            .map(PathBuf::as_path)
    }

    /// Puts the passes `shader`'s `UsePass`es name in their place; returns what is missing.
    pub fn inline_used_passes(&self, shader: &mut Shader) -> Vec<String> {
        let mut opened: HashMap<String, Result<(Shader, PathBuf), String>> = HashMap::new();
        let mut missing = Vec::new();
        for sub in &mut shader.subshaders {
            sub.passes.retain_mut(|pass| {
                let Pass::Use(target) = pass else { return true };
                let (name, pass_name) = target.rsplit_once('/').unwrap_or(("", target));
                let from = opened
                    .entry(name.to_owned())
                    .or_insert_with(|| self.open(name));
                let found = match from {
                    Ok((s, dir)) => s.used_pass(pass_name, dir).ok_or("no such pass"),
                    Err(e) => Err(e.as_str()),
                };
                match found {
                    Ok(p) => {
                        *pass = Pass::Normal(p);
                        true
                    }
                    Err(e) => {
                        missing.push(format!("UsePass \"{target}\": {e}"));
                        false
                    }
                }
            });
        }
        missing
    }

    /// Reads and parses the shader `name`, surface programs expanded.
    pub fn open(&self, name: &str) -> Result<(Shader, PathBuf), String> {
        let file = self.get(name).ok_or("no such shader")?;
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let text = shaderlab::surface::expand(&text)?;
        let shader = shaderlab::parse(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok((
            shader,
            file.parent().unwrap_or(Path::new(".")).to_path_buf(),
        ))
    }
}

/// The name in `Shader "name" {`.
pub fn shader_name(text: &str) -> Option<String> {
    let mut rest = text;
    while let Some(i) = rest.find("Shader") {
        // Not one in a comment above it.
        let line = rest[..i].rfind('\n').map_or(0, |n| n + 1);
        let comment = rest[line..i].contains("//");
        rest = &rest[i + 6..];
        if !comment && let Some(name) = rest.trim_start().strip_prefix('"') {
            return Some(name[..name.find('"')?].to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{ShaderLibrary, shader_name};

    #[test]
    fn a_used_pass_brings_its_own_shader_with_it() {
        let dir = std::env::temp_dir().join(format!("unbound-use-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lib = r#"Shader "Lib/Base" {
            CGINCLUDE
            float base;
            ENDCG
            SubShader { Tags { "LightMode"="Always" } Cull Off
                Pass { Name "Body" ZWrite Off
                    CGPROGRAM
                    float body;
                    ENDCG } } }"#;
        std::fs::write(dir.join("base.shader"), lib).unwrap();
        let mut library = ShaderLibrary::default();
        library.index(&dir);
        let mut s = shaderlab::parse(
            r#"Shader "User" {
            CGINCLUDE
            float user;
            ENDCG
            SubShader { Tags { "Queue"="Overlay" } Blend One One
                UsePass "Lib/Base/BODY"
                UsePass "Lib/Base/NONE" } }"#,
        )
        .unwrap();
        let missing = library.inline_used_passes(&mut s);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(missing, ["UsePass \"Lib/Base/NONE\": no such pass"]);
        let sub = &s.subshaders[0];
        let [shaderlab::Pass::Normal(p)] = &sub.passes[..] else {
            panic!("{:?}", sub.passes)
        };
        let source = s.program_source(sub, p).unwrap();
        assert!(source.contains("base") && source.contains("body") && !source.contains("user"));
        let state: Vec<_> = p.state_in(sub).map(|c| c.name.as_str()).collect();
        assert_eq!(state, ["Cull", "ZWrite"]);
        assert!(p.tags_in(sub).all(|(k, _)| k == "LightMode"));
    }

    #[test]
    fn reads_the_declared_name() {
        for text in [
            "// c\nShader \"Particles/Standard Unlit\"\n{",
            "// Shader \"Old\"\n/* A Shader for\n sprites */ Shader  \"Particles/Standard Unlit\" {",
        ] {
            assert_eq!(
                shader_name(text).as_deref(),
                Some("Particles/Standard Unlit")
            );
        }
        assert_eq!(shader_name("Shader"), None);
    }
}
