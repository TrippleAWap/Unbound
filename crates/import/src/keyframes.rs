//! A clip's keyframes, read straight from its YAML text. They are nearly all of it (a dance
//! is over 100 MB of them), and going through a [`crate::yaml::Node`] for each takes tens of
//! times longer.

use crate::clip::{Clip, Curve, Key};
use crate::to_value::parse_float;

/// Depth of a clip's own fields, such as `m_FloatCurves`.
const FIELD_INDENT: usize = 2;
/// Longest text of a `{x: …, y: …, z: …, w: …}`.
const MAX_VECTOR_TEXT: usize = 512;

/// The keyframes of a clip's curve lists, per curve in the lists' order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Keyframes {
    floats: Vec<Vec<Key<1>>>,
    positions: Vec<Vec<Key<3>>>,
    rotations: Vec<Vec<Key<4>>>,
    eulers: Vec<Vec<Key<3>>>,
    scales: Vec<Vec<Key<3>>>,
}

#[derive(Clone, Copy)]
enum List {
    Floats,
    Positions,
    Rotations,
    Eulers,
    Scales,
    /// The editor's own copies of the curves.
    Unused,
}

impl List {
    fn starting(line: &str) -> Option<List> {
        Some(match line {
            "m_FloatCurves:" => List::Floats,
            "m_PositionCurves:" => List::Positions,
            "m_RotationCurves:" => List::Rotations,
            "m_EulerCurves:" => List::Eulers,
            "m_ScaleCurves:" => List::Scales,
            "m_EditorCurves:" | "m_EulerEditorCurves:" => List::Unused,
            _ => return None,
        })
    }
}

/// A line without its indentation and line break.
#[derive(Clone, Copy)]
struct Line<'t> {
    content: &'t str,
    indent: usize,
    start: usize,
    next: usize,
}

struct Lines<'t> {
    text: &'t str,
    at: usize,
}

impl<'t> Lines<'t> {
    fn peek(&self) -> Option<Line<'t>> {
        let rest = &self.text[self.at..];
        if rest.is_empty() {
            return None;
        }
        let len = rest.find('\n').unwrap_or(rest.len());
        let line = rest[..len].trim_end();
        let content = line.trim_start_matches(' ');
        let indent = line.len() - content.len();
        Some(Line {
            content,
            indent,
            start: self.at + indent,
            next: (self.at + len + 1).min(self.text.len()),
        })
    }

    /// The next line of the sequence whose items sit at `indent`.
    fn next_in_sequence(&mut self, indent: usize) -> Option<Line<'t>> {
        let line = self.peek()?;
        let inside = line.indent > indent || (line.indent == indent && is_item(line.content));
        inside.then(|| {
            self.at = line.next;
            line
        })
    }
}

fn is_item(content: &str) -> bool {
    content.starts_with("- ")
}

/// Splits a clip's text into the text without keyframes (every `m_Curve` is empty) and the
/// keyframes. `None` when it isn't laid out as Unity writes it.
pub(crate) fn split(text: &str) -> Option<(String, Keyframes)> {
    let mut keyframes = Keyframes::default();
    let mut rest = String::new();
    let mut copied = 0;
    let mut list = None;
    let mut lines = Lines { text, at: 0 };
    while let Some(line) = lines.peek() {
        lines.at = line.next;
        if line.indent == FIELD_INDENT && !is_item(line.content) {
            list = List::starting(line.content);
            continue;
        }
        let Some(list) = list else {
            continue;
        };
        match line.content {
            "m_Curve:" => {}
            "m_Curve: []" => {
                match list {
                    List::Floats => keyframes.floats.push(Vec::new()),
                    List::Positions => keyframes.positions.push(Vec::new()),
                    List::Rotations => keyframes.rotations.push(Vec::new()),
                    List::Eulers => keyframes.eulers.push(Vec::new()),
                    List::Scales => keyframes.scales.push(Vec::new()),
                    List::Unused => {}
                }
                continue;
            }
            _ => continue,
        }
        rest.push_str(&text[copied..line.start + line.content.len()]);
        rest.push_str(" []\n");
        let indent = line.indent;
        match list {
            List::Floats => keyframes.floats.push(keys(&mut lines, indent)?),
            List::Positions => keyframes.positions.push(keys(&mut lines, indent)?),
            List::Rotations => keyframes.rotations.push(keys(&mut lines, indent)?),
            List::Eulers => keyframes.eulers.push(keys(&mut lines, indent)?),
            List::Scales => keyframes.scales.push(keys(&mut lines, indent)?),
            List::Unused => while lines.next_in_sequence(indent).is_some() {},
        }
        copied = lines.at;
    }
    rest.push_str(&text[copied..]);
    Some((rest, keyframes))
}

fn keys<const N: usize>(lines: &mut Lines<'_>, indent: usize) -> Option<Vec<Key<N>>> {
    let mut keys: Vec<Key<N>> = Vec::new();
    while let Some(line) = lines.next_in_sequence(indent) {
        let mut start = line.start;
        if line.indent == indent {
            keys.push(Key {
                time: 0.0,
                value: [0.0; N],
                in_slope: [0.0; N],
                out_slope: [0.0; N],
                weighted: 0,
                in_weight: [0.0; N],
                out_weight: [0.0; N],
            });
            start += "- ".len();
        } else if line.indent != indent + "- ".len() {
            return None;
        }
        let key = keys.last_mut()?;
        let field = &line.content[start - line.start..];
        let (name, value) = field.split_once(':')?;
        let vector = match name {
            "time" => {
                key.time = number(value)?;
                continue;
            }
            "weightedMode" => {
                key.weighted = value.trim().parse::<i64>().ok()? as u8;
                continue;
            }
            "serializedVersion" | "tangentMode" => continue,
            "value" => &mut key.value,
            "inSlope" => &mut key.in_slope,
            "outSlope" => &mut key.out_slope,
            "inWeight" => &mut key.in_weight,
            "outWeight" => &mut key.out_weight,
            _ => return None,
        };
        if N == 1 {
            *vector = [number(value)?; N];
            continue;
        }
        // Unity wraps long ones.
        let from = start + name.len() + 1;
        let text = lines.text[from..].trim_start();
        let limit = text.len().min(MAX_VECTOR_TEXT);
        let len = text.as_bytes()[..limit].iter().position(|&b| b == b'}')?;
        *vector = components(text[..len].strip_prefix('{')?)?;
        let end = lines.text.len() - text.len() + len;
        while lines.at <= end {
            lines.at = lines.peek()?.next;
        }
    }
    keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    Some(keys)
}

fn components<const N: usize>(text: &str) -> Option<[f32; N]> {
    let mut out = [0.0; N];
    for part in text.split(',') {
        let (name, value) = part.split_once(':')?;
        let i = ["x", "y", "z", "w"]
            .iter()
            .position(|n| *n == name.trim())?;
        *out.get_mut(i)? = number(value)?;
    }
    Some(out)
}

fn number(text: &str) -> Option<f32> {
    parse_float(text.trim()).map(|x| x as f32)
}

impl Keyframes {
    /// Puts the keyframes into the curves they were split from.
    pub(crate) fn fill(self, clip: &mut Clip) -> Result<(), String> {
        fn fill<K, const N: usize>(
            curves: &mut [(K, Curve<N>)],
            keys: Vec<Vec<Key<N>>>,
        ) -> Result<(), String> {
            if curves.len() != keys.len() {
                return Err("curves don't line up with their keyframes".into());
            }
            for ((_, curve), keys) in curves.iter_mut().zip(keys) {
                curve.keys = keys;
            }
            Ok(())
        }
        fill(&mut clip.floats, self.floats)?;
        fill(&mut clip.positions, self.positions)?;
        fill(&mut clip.rotations, self.rotations)?;
        fill(&mut clip.eulers, self.eulers)?;
        fill(&mut clip.scales, self.scales)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;
    use crate::unitypackage::PackageAsset;

    const GUID: &str = "0123456789abcdef0123456789abcdef";
    const CLIP: &str = "%YAML 1.1
%TAG !u! tag:unity3d.com,2011:
--- !u!74 &7400000
AnimationClip:
  m_Name: Wave
  m_RotationCurves:
  - curve:
      serializedVersion: 2
      m_Curve:
      - serializedVersion: 3
        time: 0
        value: {x: 0.00000012345679, y: -0.70710677, z: 1.5, w: 0.70710677}
        inSlope: {x: 0.00000012345679, y: -0.00000012345679, z: 0.00000012345679,
          w: 0.5}
        outSlope: {x: Infinity, y: -Infinity, z: 0, w: 1e-7}
        tangentMode: 0
        weightedMode: 3
        inWeight: {x: 0.33333334, y: 0.33333334, z: 0.33333334, w: 0.33333334}
        outWeight: {x: 0.1, y: 0.33333334, z: 0.33333334, w: 0.33333334}
      - serializedVersion: 3
        time: 1.25
        value: {x: 0, y: 0, z: 0, w: 1}
      m_PreInfinity: 2
      m_PostInfinity: 1
      m_RotationOrder: 4
    path: Armature/Hips
  m_CompressedRotationCurves: []
  m_FloatCurves:
  - curve:
      serializedVersion: 2
      m_Curve:
      - serializedVersion: 3
        time: 0.5
        value: 2
        inSlope: 0
        outSlope: Infinity
      - serializedVersion: 3
        time: 0.25
        value: 1
        inSlope: 0
        outSlope: 0
      m_PreInfinity: 2
      m_PostInfinity: 2
      m_RotationOrder: 4
    attribute: m_IsActive
    path: \"m_Curve: hat\"
    classID: 1
  - curve:
      m_Curve: []
    attribute: Empty
    path:
    classID: 95
  m_SampleRate: 60
  m_EditorCurves:
  - curve:
      m_Curve:
      - serializedVersion: 3
        time: 0
        value: 9
    attribute: m_IsActive
";

    fn project(text: &str) -> Project {
        let asset = PackageAsset {
            path: "Assets/Wave.anim".into(),
            data: Some(text.as_bytes().into()),
            meta: None,
        };
        Project::from_assets([(GUID.to_string(), asset)].into())
    }

    #[test]
    fn a_clip_reads_the_same_with_its_keyframes_apart() {
        for text in [CLIP.to_string(), CLIP.replace('\n', "\r\n")] {
            let mut project = project(&text);
            assert!(Clip::split(&project, GUID).is_some());
            let ours = Clip::load(&mut project, GUID).unwrap();
            let doc = &project.documents(GUID).unwrap().unwrap()[0];
            let value = project.convert(doc).value.unwrap();
            let whole = Clip::from_document(&project, doc, &value, None).unwrap();
            assert_eq!(format!("{ours:?}"), format!("{whole:?}"));
            assert_eq!(ours.floats[0].1.keys.len(), 2);
        }
    }

    #[test]
    fn unknown_layouts_are_left_to_the_yaml_reader() {
        let text = CLIP.replace("        value: 2\n", "        value: two\n");
        assert_eq!(split(&text), None);
        let text = CLIP.replace("        value: 2\n", "        other: 2\n");
        assert_eq!(split(&text), None);
    }
}
