//! Unity's built-in shaders that a bundle can reference instead of carrying them.

mod table;

pub use table::LEGACY_SHADERS;

/// Path ID and name of the other shaders of `Resources/unity_builtin_extra` an avatar may use.
pub const EXTRA_SHADERS: &[(i64, &str)] = &[
    (45, "Standard (Specular setup)"),
    (46, "Standard"),
    (47, "Autodesk Interactive"),
    (101, "FX/Flare"),
    (103, "Skybox/Cubemap"),
    (104, "Skybox/6 Sided"),
    (106, "Skybox/Procedural"),
    (108, "Skybox/Panoramic"),
    (210, "Particles/Standard Surface"),
    (211, "Particles/Standard Unlit"),
    (10700, "Mobile/Skybox"),
    (10701, "Mobile/VertexLit"),
    (10703, "Mobile/Diffuse"),
    (10704, "Mobile/Bumped Diffuse"),
    (10705, "Mobile/Bumped Specular"),
    (
        10706,
        "Mobile/Bumped Specular (1 Directional Realtime Light)",
    ),
    (10707, "Mobile/VertexLit (Only Directional Lights)"),
    (10708, "Mobile/Unlit (Supports Lightmap)"),
    (10720, "Mobile/Particles/Additive"),
    (10721, "Mobile/Particles/Alpha Blended"),
    (10722, "Mobile/Particles/VertexLit Blended"),
    (10723, "Mobile/Particles/Multiply"),
    (10750, "Unlit/Transparent"),
    (10751, "Unlit/Transparent Cutout"),
    (10752, "Unlit/Texture"),
    (10753, "Sprites/Default"),
    (10755, "Unlit/Color"),
    (10757, "Sprites/Mask"),
    (10760, "UI/Unlit/Transparent"),
    (10761, "UI/Unlit/Detail"),
    (10762, "UI/Unlit/Text"),
    (10763, "UI/Unlit/Text Detail"),
    (10764, "UI/Lit/Transparent"),
    (10765, "UI/Lit/Bumped"),
    (10766, "UI/Lit/Detail"),
    (10767, "UI/Lit/Refraction"),
    (10768, "UI/Lit/Refraction Detail"),
    (10770, "UI/Default"),
    (10782, "UI/Default Font"),
    (10783, "UI/DefaultETC1"),
    (10800, "Sprites/Diffuse"),
];

/// The name of a shader in `unity_builtin_extra`.
pub fn shader_name(path_id: i64) -> Option<&'static str> {
    let legacy = LEGACY_SHADERS.iter().map(|s| (s.0, s.1));
    legacy
        .chain(EXTRA_SHADERS.iter().copied())
        .find(|s| s.0 == path_id)
        .map(|s| s.1)
}

/// The path ID of a built-in shader by name.
pub fn shader_id(name: &str) -> Option<i64> {
    let legacy = LEGACY_SHADERS.iter().map(|s| (s.0, s.1));
    legacy
        .chain(EXTRA_SHADERS.iter().copied())
        .find(|s| s.1 == name)
        .map(|s| s.0)
}

/// A `Fallback` resolved to a Legacy shader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyFallback {
    /// The shader's path ID followed by its own fallback chain: the top-level `m_Dependencies`
    /// (ref-fallbackdiffuse: `Diffuse` → [7, 6]).
    pub dependencies: Vec<i64>,
    /// Every keyword of the chain's shaders, first seen first.
    pub keywords: Vec<&'static str>,
}

/// Resolves a `Fallback "<name>"` against [`LEGACY_SHADERS`] as Unity does: the exact name, or
/// the name under `Legacy Shaders/` (`"Diffuse"`).
pub fn legacy_fallback(name: &str) -> Option<LegacyFallback> {
    let find = |pred: &dyn Fn(i64, &str) -> bool| LEGACY_SHADERS.iter().find(|s| pred(s.0, s.1));
    let legacy = format!("Legacy Shaders/{name}");
    let &(id, _, deps, _) = find(&|_, n| n == name || n == legacy)?;
    let dependencies: Vec<i64> = std::iter::once(id).chain(deps.iter().copied()).collect();
    let mut keywords = Vec::new();
    for &d in &dependencies {
        let shader = find(&|p, _| p == d)?;
        for &k in shader.3 {
            if !keywords.contains(&k) {
                keywords.push(k);
            }
        }
    }
    Some(LegacyFallback {
        dependencies,
        keywords,
    })
}

#[cfg(test)]
mod tests {
    use super::legacy_fallback;

    #[test]
    fn resolves_legacy_names() {
        let chain = |n| legacy_fallback(n).map(|f| f.dependencies);
        assert_eq!(chain("Diffuse"), Some(vec![7, 6]));
        assert_eq!(chain("VertexLit"), Some(vec![6]));
        assert_eq!(chain("Legacy Shaders/Diffuse"), Some(vec![7, 6]));
        assert_eq!(chain("Standard"), None);
        assert_eq!(legacy_fallback("Diffuse").unwrap().keywords.len(), 25);
    }
}
