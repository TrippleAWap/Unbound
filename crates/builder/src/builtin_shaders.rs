//! Unity's built-in shaders that a bundle can reference instead of carrying them.

mod table;

pub use table::LEGACY_SHADERS;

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
