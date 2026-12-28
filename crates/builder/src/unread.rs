//! Leaves the textures out of a bundle that its materials have but none of their shaders' programs
//! read, such as those of features that are switched off.

use std::collections::{BTreeSet, HashMap, HashSet};

use unity_assets::value::Value;

use crate::pack::{get_pptr, pptrs_mut, set_pptr};

/// VRChat replaces a shader by one of its own for those who hide it. These may be shown then.
const FALLBACK_TEXTURES: [&str; 14] = [
    "_BumpMap",
    "_Cube",
    "_DetailAlbedoMap",
    "_DetailMask",
    "_DetailNormalMap",
    "_EmissionMap",
    "_MainTex",
    "_MatCap",
    "_MetallicGlossMap",
    "_OcclusionMap",
    "_ParallaxMap",
    "_Ramp",
    "_SpecGlossMap",
    "_SpecularMap",
];

/// The path ID of the material's shader, if that is in the bundle.
pub(crate) fn shader_of(material: &Value) -> Option<i64> {
    let Some(Value::Object(shader)) = material.get("m_Shader") else {
        return None;
    };
    let (file, id) = get_pptr(shader);
    (file == 0 && id != 0).then_some(id)
}

/// The texture slots of `material` that stay filled only if its shader reads them.
fn slots(material: &mut Value) -> impl Iterator<Item = (&str, &mut Value)> {
    let slots = material
        .get_mut("m_SavedProperties")
        .and_then(|p| p.get_mut("m_TexEnvs"));
    let slots = match slots {
        Some(Value::Map(slots)) => slots.as_mut_slice(),
        _ => &mut [],
    };
    let named = slots
        .iter_mut()
        .filter_map(|(name, slot)| Some((name.as_str()?, slot)));
    named.filter(|(name, _)| !FALLBACK_TEXTURES.contains(name))
}

/// The names of the filled texture slots of `material` that stay only if its shader reads them.
pub(crate) fn textures_of(material: &mut Value) -> BTreeSet<String> {
    let mut textures = BTreeSet::new();
    for (name, slot) in slots(material) {
        pptrs_mut(slot, &mut |texture| {
            if get_pptr(texture).1 != 0 {
                textures.insert(name.to_string());
            }
        });
    }
    textures
}

/// Empties the texture slots of `material` that its shader doesn't read. `read_by`: the texture
/// names that programs read, by the path ID of the shader. Returns the path IDs of the textures.
pub(crate) fn clear_unread(
    material: &mut Value,
    read_by: &HashMap<i64, BTreeSet<String>>,
) -> Vec<i64> {
    match shader_of(material).and_then(|shader| read_by.get(&shader)) {
        Some(read) => clear_all_but(material, read),
        None => Vec::new(),
    }
}

/// Empties the texture slots of `material` whose names aren't in `read`. Returns the path IDs of
/// the textures.
pub(crate) fn clear_all_but(material: &mut Value, read: &BTreeSet<String>) -> Vec<i64> {
    let mut cleared = Vec::new();
    for (_, slot) in slots(material).filter(|(name, _)| !read.contains(*name)) {
        pptrs_mut(slot, &mut |texture| {
            let (file, id) = get_pptr(texture);
            if file == 0 && id != 0 {
                cleared.push(id);
            }
            set_pptr(texture, 0, 0);
        });
    }
    cleared
}

/// Those of `candidates` that none of `values` refers to.
pub(crate) fn unreferenced<'v>(
    candidates: Vec<i64>,
    values: impl Iterator<Item = &'v mut Value>,
) -> HashSet<i64> {
    let mut left: HashSet<i64> = candidates.into_iter().collect();
    for value in values {
        pptrs_mut(value, &mut |o| {
            let (file, id) = get_pptr(o);
            if file == 0 {
                left.remove(&id);
            }
        });
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assetbundle::{class, pptr};
    use crate::typetrees::TypeTrees;
    use unity_assets::value::Object;
    use unity_assets::write::default_value;

    const SHADER: i64 = 9;

    fn material(textures: &[(&str, i64)]) -> Value {
        let trees = TypeTrees::unity_2022_3_22f1();
        let mut material = default_value(trees.class(class::MATERIAL).unwrap());
        material.set("m_Shader", pptr(0, SHADER)).unwrap();
        let slot = |&(name, id): &(&str, i64)| {
            let slot = Object {
                type_name: "UnityTexEnv".into(),
                fields: vec![("m_Texture".into(), pptr(0, id))],
            };
            (Value::String(name.into()), Value::Object(slot))
        };
        let slots = Value::Map(textures.iter().map(slot).collect());
        material.set("m_SavedProperties.m_TexEnvs", slots).unwrap();
        material
    }

    fn reads(names: &[&str]) -> HashMap<i64, BTreeSet<String>> {
        HashMap::from([(SHADER, names.iter().map(|n| n.to_string()).collect())])
    }

    #[test]
    fn only_textures_no_program_or_fallback_reads_are_cleared() {
        let slots = [("_Matcap2nd", 1), ("_MainTex", 2), ("_Glitter", 3)];
        let mut m = material(&slots);
        assert_eq!(clear_unread(&mut m, &reads(&["_Matcap2nd"])), [3]);
        assert_eq!(clear_unread(&mut m, &reads(&[])), [1]);
        assert_eq!(clear_unread(&mut m, &reads(&[])), Vec::<i64>::new());
    }

    #[test]
    fn a_material_of_an_unknown_shader_keeps_its_textures() {
        let mut m = material(&[("_Glitter", 3)]);
        assert_eq!(clear_unread(&mut m, &HashMap::new()), Vec::<i64>::new());
    }

    #[test]
    fn a_texture_another_material_shows_stays() {
        let mut first = material(&[("_Glitter", 3), ("_Rim", 4)]);
        let mut second = material(&[("_MainTex", 3)]);
        let cleared = clear_unread(&mut first, &reads(&[]));
        let left_out = unreferenced(cleared, [&mut first, &mut second].into_iter());
        assert_eq!(left_out, HashSet::from([4]));
    }
}
