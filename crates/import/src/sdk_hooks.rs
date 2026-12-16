//! VRChat SDK serialization callbacks (`ISerializationCallbackReceiver`) that change what Unity
//! writes into a bundle: `OnAfterDeserialize` runs when the prefab's YAML is loaded,
//! `OnBeforeSerialize` when the bundle is built. Reimplemented from the SDK's behaviour
//! (SDK 3.10.7, read with ilspycmd); only types whose callbacks touch serialized fields are here.

use unity_assets::value::Value;

/// `VRC.Dynamics.DynamicsUsageFlags.Everything`.
const USAGE_EVERYTHING: i64 = -1;
/// `VRC.Dynamics.DynamicsUsageFlags.Nothing`.
const USAGE_NOTHING: i64 = 0;
/// `VRCPhysBoneBase.AdvancedBool`: False, True, Other.
const ADVANCED_FALSE: i64 = 0;
const ADVANCED_TRUE: i64 = 1;
const ADVANCED_OTHER: i64 = 2;

/// Applies the load and save callbacks of script `namespace.class` to its converted value.
pub fn load_and_save(namespace: &str, class: &str, v: &mut Value) -> Result<(), String> {
    if (namespace, class)
        == (
            "VRC.SDK3.Dynamics.PhysBone.Components",
            "VRCPhysBoneCollider",
        )
    {
        physbone_collider(v)?;
    }
    Ok(())
}

/// `VRCPhysBoneColliderBase`: version 0 data kept global collision as usage flags; loading turns
/// them into `globalCollision`, and saving stamps version 1.
fn physbone_collider(v: &mut Value) -> Result<(), String> {
    let int = |v: &Value, f: &str| v.get(f).and_then(Value::as_i64).ok_or(format!("no {f}"));
    let e = |e: unity_assets::Error| e.to_string();
    if int(v, "_globalCollisionSerializationVersion")? < 1 {
        let global = match int(v, "globalCollisionFlags")? {
            USAGE_EVERYTHING => ADVANCED_TRUE,
            USAGE_NOTHING => ADVANCED_FALSE,
            _ => ADVANCED_OTHER,
        };
        v.set("globalCollision", Value::Int(global)).map_err(e)?;
    }
    v.set("_globalCollisionSerializationVersion", Value::Int(1))
        .map_err(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use unity_assets::value::Object;

    fn collider(version: i64, flags: i64, global: i64) -> Value {
        Value::Object(Object {
            type_name: "MonoBehaviour".into(),
            fields: vec![
                ("globalCollision".into(), Value::Int(global)),
                ("globalCollisionFlags".into(), Value::Int(flags)),
                (
                    "_globalCollisionSerializationVersion".into(),
                    Value::Int(version),
                ),
            ],
        })
    }

    #[test]
    fn old_collider_global_collision_is_upgraded() {
        let ns = "VRC.SDK3.Dynamics.PhysBone.Components";
        for (flags, want) in [(-1, 1), (0, 0), (1, 2)] {
            let mut v = collider(0, flags, 0);
            load_and_save(ns, "VRCPhysBoneCollider", &mut v).unwrap();
            assert_eq!(v.get("globalCollision").and_then(Value::as_i64), Some(want));
            assert_eq!(
                v.get("_globalCollisionSerializationVersion")
                    .and_then(Value::as_i64),
                Some(1)
            );
        }
        // Version 1 data keeps its own setting.
        let mut v = collider(1, -1, 0);
        load_and_save(ns, "VRCPhysBoneCollider", &mut v).unwrap();
        assert_eq!(v.get("globalCollision").and_then(Value::as_i64), Some(0));
    }
}
