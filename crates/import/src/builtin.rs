//! Assets of Unity's `Resources/unity_builtin_extra` that prefabs refer to. A player doesn't
//! have most of that file, so Unity's build copies what an avatar uses into its bundle; we make
//! the same materials, compile the shaders from Unity's published sources, and draw our own
//! particle texture.

use builder::assetbundle::{class, floats, pptr};
use builder::pack::Loaded;
use builder::texture::{TEXTURE_2D, Texture2DDesc, texture_2d};
use builder::typetrees::TypeTrees;
use unity_assets::value::{Object, Value};
use unity_assets::write::default_value;

/// The soft dot particles use.
const PARTICLE: i64 = 10300;
const PARTICLE_SYSTEM: i64 = 10307;

/// Built-in materials: path ID, name, shader, `_MainTex`.
///
/// [uncertain] Default-ParticleSystem really uses Particles/Standard Unlit set to
/// premultiplied alpha; the legacy shader draws the same without its many variants.
const MATERIALS: &[(i64, &str, i64, Option<i64>)] = &[
    (10301, "Default-Particle", 207, Some(PARTICLE)),
    (10302, "Default-Diffuse", 7, None),
    (10303, "Default-Material", 46, None),
    (10306, "Default-Line", 207, None),
    (10308, "Default-ParticleSystem", 207, Some(PARTICLE_SYSTEM)),
    (10754, "Sprites-Default", 10753, None),
    (10758, "Sprites-Mask", 10757, None),
];

/// Object `path_id` of `unity_builtin_extra`; its references have `m_FileID` 0. `None` when it
/// is one we don't have.
pub fn load(trees: &TypeTrees, path_id: i64) -> Result<Option<Loaded>, String> {
    if builder::builtin_shaders::shader_name(path_id).is_some() {
        return Ok(Some(Loaded::Shader));
    }
    if let Some(&(_, name, shader, texture)) = MATERIALS.iter().find(|m| m.0 == path_id) {
        return Ok(Some(Loaded::Object {
            class_id: class::MATERIAL,
            value: material(trees, name, shader, texture)?,
        }));
    }
    if matches!(path_id, PARTICLE | PARTICLE_SYSTEM) {
        return Ok(Some(Loaded::Object {
            class_id: TEXTURE_2D,
            value: soft_dot(trees)?,
        }));
    }
    Ok(None)
}

fn material(
    trees: &TypeTrees,
    name: &str,
    shader: i64,
    texture: Option<i64>,
) -> Result<Value, String> {
    let mut v = default_value(
        trees
            .class(class::MATERIAL)
            .ok_or("no Material type tree")?,
    );
    let textures = texture
        .map(|t| {
            let env = Object {
                type_name: "UnityTexEnv".into(),
                fields: vec![
                    ("m_Texture".into(), pptr(0, t)),
                    ("m_Scale".into(), floats(&["x", "y"], &[1.0, 1.0])),
                    ("m_Offset".into(), floats(&["x", "y"], &[0.0, 0.0])),
                ],
            };
            (Value::String("_MainTex".into()), Value::Object(env))
        })
        .into_iter()
        .collect();
    for (k, x) in [
        ("m_Name", Value::String(name.into())),
        ("m_Shader", pptr(0, shader)),
        // The shader's own.
        ("m_CustomRenderQueue", Value::Int(-1)),
        ("m_SavedProperties.m_TexEnvs", Value::Map(textures)),
    ] {
        v.set(k, x).map_err(|e| format!("Material {k}: {e}"))?;
    }
    Ok(v)
}

/// A white dot fading out to its edge, in color and alpha (it is drawn premultiplied).
fn soft_dot(trees: &TypeTrees) -> Result<Value, String> {
    let levels: Vec<Vec<u8>> = (0..=6)
        .map(|m| {
            let size = 64 >> m;
            let at = |x: i32| (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            (0..size * size)
                .flat_map(|i| {
                    let r = at(i % size).hypot(at(i / size)).min(1.0);
                    let t = 1.0 - r;
                    [(t * t * (3.0 - 2.0 * t) * 255.0 + 0.5) as u8; 4]
                })
                .collect()
        })
        .collect();
    texture_2d(
        trees,
        &Texture2DDesc {
            name: "Default-Particle",
            width: 64,
            height: 64,
            format: crate::texture::format::RGBA32,
            cube: false,
            levels: &levels,
            srgb: true,
            filter: 1,
            aniso: 1,
            mip_bias: 0.0,
            wrap: [1, 1],
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_objects_fit_their_type_trees() {
        let trees = TypeTrees::unity_2022_3_22f1();
        for (id, ..) in MATERIALS {
            for id in [*id, PARTICLE] {
                let Some(Loaded::Object { class_id, value }) = load(&trees, id).unwrap() else {
                    panic!("{id}")
                };
                unity_assets::write::write_value(trees.class(class_id).unwrap(), &value).unwrap();
            }
        }
        assert!(matches!(load(&trees, 46), Ok(Some(Loaded::Shader))));
        assert!(load(&trees, 10905).unwrap().is_none());
    }
}
