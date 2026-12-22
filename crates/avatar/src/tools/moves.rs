//! Modular Avatar's Reactive Move: constraints that take an object elsewhere while they weigh.

use std::collections::{BTreeMap, HashMap};

use import::math::{Quat, Vec3};
use import::sdk::{self, CONSTRAINT};
use import::yaml::Node;
use import::yaml_edit::{local_ref, map_of, text, vector};

use super::animators::Work;
use super::docs::{boolean, number};
use super::effects::{Binding, Effect, Value};
use super::modular::{REACTIVE_MOVE, body, components, object};

/// Sources a constraint keeps in fields of their own.
const MAX_SOURCES: usize = 16;

/// A part of a transform, by the constraint that sets it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Channel {
    Position,
    Rotation,
    Scale,
}

impl Channel {
    fn constraint(self) -> &'static str {
        match self {
            Channel::Position => "VRCPositionConstraint",
            Channel::Rotation => "VRCRotationConstraint",
            Channel::Scale => "VRCScaleConstraint",
        }
    }
}

struct Move {
    component: i64,
    /// `None`: back to where it was.
    to: Option<usize>,
    /// Stays wherever in the world it is.
    freezes: bool,
}

fn degrees(q: Quat) -> Vec3 {
    let [x, y, z, w] = q;
    // Unity turns around z, then x, then y.
    let angles = [
        (2.0 * (w * x - y * z)).clamp(-1.0, 1.0).asin(),
        (2.0 * (w * y + x * z)).atan2(1.0 - 2.0 * (x * x + y * y)),
        (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (x * x + z * z)),
    ];
    angles.map(f32::to_degrees)
}

fn weight(source: usize) -> String {
    format!("Sources.source{source}.Weight")
}

/// Adds the constraints; returns what each Reactive Move, by component, sets on them.
pub(super) fn add_constraints(w: &mut Work<'_>) -> Result<HashMap<i64, Vec<Effect>>, String> {
    let mut by_target: BTreeMap<(usize, Channel), Vec<Move>> = BTreeMap::new();
    for (n, component) in components(w.scene, REACTIVE_MOVE) {
        let b = body(w.scene, component);
        let Some(target) = object(w.scene, b, "m_toMove") else {
            continue;
        };
        let to = object(w.scene, b, "m_whereTo");
        let freezes = boolean(b, "m_fixToWorld") || to == Some(target);
        let channels = [
            ("m_setPosition", Channel::Position),
            ("m_setRotation", Channel::Rotation),
            ("m_setScale", Channel::Scale),
        ];
        for (_, channel) in channels.into_iter().filter(|(f, _)| boolean(b, f)) {
            let moves = by_target.entry((target, channel)).or_default();
            moves.push(Move {
                component,
                to: to.filter(|_| !freezes),
                freezes,
            });
        }
        if !freezes && number(b, "m_transitionTime") > 0.0 {
            w.notes.push(format!(
                "{}: Reactive Move moves at once; its transition time is ignored",
                w.scene.objects[n].name
            ));
        }
    }
    let mut out: HashMap<i64, Vec<Effect>> = HashMap::new();
    for ((target, channel), moves) in by_target {
        let mut sources: Vec<usize> = moves.iter().filter_map(|m| m.to).collect();
        sources.sort_unstable();
        sources.dedup();
        if sources.len() > MAX_SOURCES {
            return Err(format!(
                "{} moves to more than {MAX_SOURCES} places",
                w.scene.objects[target].name
            ));
        }
        add_constraint(w, target, channel, &sources)?;
        for m in moves {
            let set = |attribute: String, on: bool| Effect {
                binding: Binding::field(target, channel.constraint(), attribute),
                value: Value::on(on),
                rest: Some(Value::on(false)),
            };
            let effects = out.entry(m.component).or_default();
            effects.push(set("GlobalWeight".into(), m.freezes || m.to.is_some()));
            effects.push(set("FreezeToWorld".into(), m.freezes));
            let weights = sources.iter().enumerate();
            effects.extend(weights.map(|(i, s)| set(weight(i), m.to == Some(*s))));
        }
    }
    Ok(out)
}

fn add_constraint(
    w: &mut Work<'_>,
    n: usize,
    channel: Channel,
    sources: &[usize],
) -> Result<(), String> {
    let class = channel.constraint();
    let owner = w.scene.objects[n].game_object;
    let mut body = sdk::component(w.project.trees(), class, CONSTRAINT, owner)?;
    let own = w.scene.objects[n].local;
    let (field, rest) = match channel {
        Channel::Position => ("PositionAtRest", own.position),
        Channel::Rotation => ("RotationAtRest", degrees(own.rotation)),
        Channel::Scale => ("ScaleAtRest", own.scale),
    };
    let mut list = map_of([("totalLength", text(sources.len()))]);
    for (i, &s) in sources.iter().enumerate() {
        let source = map_of([
            ("SourceTransform", local_ref(w.scene.objects[s].transform)),
            ("Weight", text(0)),
        ]);
        list.set(&format!("source{i}"), source);
    }
    let fields: [(&str, Node); 5] = [
        ("IsActive", text(1)),
        ("Locked", text(1)),
        ("GlobalWeight", text(0)),
        ("Sources", list),
        (field, vector(&rest)),
    ];
    for (field, value) in fields {
        body.set(field, value);
    }
    w.scene.add_component(n, class, body);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use import::math::qmul;

    #[test]
    fn angles_give_the_rotation_back() {
        let around = |axis: usize, degrees: f32| {
            let (sin, cos) = (degrees.to_radians() * 0.5).sin_cos();
            let mut q = [0.0, 0.0, 0.0, cos];
            q[axis] = sin;
            q
        };
        for [x, y, z] in [[10.0, 20.0, 30.0], [-80.0, 170.0, -45.0], [0.0, 0.0, 90.0]] {
            let q = qmul(around(1, y), qmul(around(0, x), around(2, z)));
            for (angle, expected) in degrees(q).into_iter().zip([x, y, z]) {
                assert!((angle - expected).abs() < 1e-2, "{angle} {expected}");
            }
        }
    }
}
