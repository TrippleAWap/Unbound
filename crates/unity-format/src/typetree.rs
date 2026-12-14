//! TypeTree structures and parsing (spec §3.6, §3.7).

use crate::error::{Error, Result};
use crate::reader::Reader;

/// `metaFlag` bit: align the stream to 4 bytes after this node (spec §3.6, §4.2).
pub const ALIGN_BYTES: i32 = 0x4000;

/// One flattened TypeTree node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeTreeNode {
    /// Node version.
    pub version: i32,
    /// Depth (0 = root).
    pub level: u8,
    /// Type flags (bit0 believed to be IsArray; unused).
    pub type_flags: i32,
    /// Type name, e.g. `"Vector3f"`.
    pub type_name: String,
    /// Field name, e.g. `"m_LocalPosition"`.
    pub name: String,
    /// Fixed byte size, or -1 when variable.
    pub byte_size: i32,
    /// Node index.
    pub index: i32,
    /// Meta flags (`0x4000` = align after).
    pub meta_flag: i32,
    /// Reference type hash (v >= 19).
    pub ref_type_hash: u64,
}

impl TypeTreeNode {
    /// Whether the node requests 4-byte alignment after it.
    pub fn aligns(&self) -> bool {
        self.meta_flag & ALIGN_BYTES != 0
    }
}

/// A pre-order list of nodes with precomputed subtree ends.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypeTree {
    nodes: Vec<TypeTreeNode>,
    ends: Vec<usize>,
}

impl TypeTree {
    /// Builds a tree from flattened nodes, validating that levels form a proper pre-order.
    pub fn from_nodes(nodes: Vec<TypeTreeNode>) -> Result<Self> {
        if let Some(first) = nodes.first() {
            if first.level != 0 {
                return Err(Error::malformed("type tree root has non-zero level"));
            }
        }
        for w in nodes.windows(2) {
            if u16::from(w[1].level) > u16::from(w[0].level) + 1 {
                return Err(Error::malformed("type tree level jumps by more than one"));
            }
        }
        if nodes.iter().skip(1).any(|n| n.level == 0) {
            return Err(Error::malformed("type tree has multiple roots"));
        }
        let mut ends = vec![nodes.len(); nodes.len()];
        let mut stack: Vec<usize> = Vec::new();
        for (i, n) in nodes.iter().enumerate() {
            while let Some(&top) = stack.last() {
                if nodes[top].level >= n.level {
                    ends[top] = i;
                    stack.pop();
                } else {
                    break;
                }
            }
            stack.push(i);
        }
        Ok(Self { nodes, ends })
    }

    /// All nodes.
    pub fn nodes(&self) -> &[TypeTreeNode] {
        &self.nodes
    }

    /// Root node, if any.
    pub fn root(&self) -> Option<&TypeTreeNode> {
        self.nodes.first()
    }

    /// Exclusive end index of the subtree rooted at `i`.
    pub fn subtree_end(&self, i: usize) -> usize {
        self.ends.get(i).copied().unwrap_or(self.nodes.len())
    }

    /// Indices of the direct children of node `i`.
    pub fn children(&self, i: usize) -> Children<'_> {
        Children {
            tree: self,
            next: i + 1,
            end: self.subtree_end(i),
        }
    }

    /// Parses the blob format (v10, v>=12; spec §3.6).
    pub fn parse_blob(r: &mut Reader<'_>, format: u32) -> Result<Self> {
        let node_size = if format >= 19 { 32 } else { 24 };
        let count = r.count(node_size)?;
        let str_size = r.count(1)?;
        struct Raw {
            version: u16,
            level: u8,
            flags: u8,
            type_off: u32,
            name_off: u32,
            byte_size: i32,
            index: i32,
            meta: i32,
            hash: u64,
        }
        let mut raws = Vec::with_capacity(count);
        for _ in 0..count {
            raws.push(Raw {
                version: r.u16()?,
                level: r.u8()?,
                flags: r.u8()?,
                type_off: r.u32()?,
                name_off: r.u32()?,
                byte_size: r.i32()?,
                index: r.i32()?,
                meta: r.i32()?,
                hash: if format >= 19 { r.u64()? } else { 0 },
            });
        }
        let strings = r.bytes(str_size)?;
        let nodes = raws
            .into_iter()
            .map(|n| {
                Ok(TypeTreeNode {
                    version: i32::from(n.version),
                    level: n.level,
                    type_flags: i32::from(n.flags),
                    type_name: resolve_string(strings, n.type_off)?,
                    name: resolve_string(strings, n.name_off)?,
                    byte_size: n.byte_size,
                    index: n.index,
                    meta_flag: n.meta,
                    ref_type_hash: n.hash,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Self::from_nodes(nodes)
    }

    /// Parses the legacy recursive format (v<10, v=11; spec §3.7).
    pub fn parse_legacy(r: &mut Reader<'_>, format: u32) -> Result<Self> {
        let mut nodes = Vec::new();
        read_legacy_node(r, format, 0, &mut nodes)?;
        Self::from_nodes(nodes)
    }
}

/// Iterator over direct child indices.
pub struct Children<'a> {
    tree: &'a TypeTree,
    next: usize,
    end: usize,
}

impl Iterator for Children<'_> {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        if self.next >= self.end {
            return None;
        }
        let i = self.next;
        self.next = self.tree.subtree_end(i);
        Some(i)
    }
}

const MAX_LEGACY_DEPTH: u8 = 64;

fn read_legacy_node(
    r: &mut Reader<'_>,
    format: u32,
    level: u8,
    out: &mut Vec<TypeTreeNode>,
) -> Result<()> {
    if level > MAX_LEGACY_DEPTH {
        return Err(Error::limit("legacy type tree too deep"));
    }
    let type_name = r.cstring()?;
    let name = r.cstring()?;
    let byte_size = r.i32()?;
    if format == 2 {
        let _variable_count = r.i32()?;
    }
    let index = if format != 3 { r.i32()? } else { 0 };
    let type_flags = r.i32()?;
    let version = r.i32()?;
    let meta_flag = if format != 3 { r.i32()? } else { 0 };
    out.push(TypeTreeNode {
        version,
        level,
        type_flags,
        type_name,
        name,
        byte_size,
        index,
        meta_flag,
        ref_type_hash: 0,
    });
    let children = r.count(1)?;
    for _ in 0..children {
        read_legacy_node(r, format, level + 1, out)?;
    }
    Ok(())
}

fn resolve_string(local: &[u8], off: u32) -> Result<String> {
    if off & 0x8000_0000 != 0 {
        let off = off & 0x7FFF_FFFF;
        Ok(common_string(off).map_or_else(
            || {
                // SPEC-GAP: §3.6 the full 2022.3 common-string table is not pinned; unknown
                // offsets get a placeholder name and are read via byteSize where possible.
                tracing::warn!(off, "unknown common-string offset");
                format!("<common:{off}>")
            },
            str::to_owned,
        ))
    } else {
        let off = off as usize;
        let rest = local.get(off..).ok_or_else(|| {
            Error::malformed(format!("type tree string offset {off} out of range"))
        })?;
        let end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
    }
}

/// Unity's built-in common string table, in order (AS CommonString.cs). Offsets are cumulative
/// byte positions of the null-terminated concatenation.
// SPEC-GAP: §3.6/§9 believed append-only; entries newer than `Hash128` are not included.
const COMMON_STRINGS: &[&str] = &[
    "AABB",
    "AnimationClip",
    "AnimationCurve",
    "AnimationState",
    "Array",
    "Base",
    "BitField",
    "bitset",
    "bool",
    "char",
    "ColorRGBA",
    "Component",
    "data",
    "deque",
    "double",
    "dynamic_array",
    "FastPropertyName",
    "first",
    "float",
    "Font",
    "GameObject",
    "Generic Mono",
    "GradientNEW",
    "GUID",
    "GUIStyle",
    "int",
    "list",
    "long long",
    "map",
    "Matrix4x4f",
    "MdFour",
    "MonoBehaviour",
    "MonoScript",
    "m_ByteSize",
    "m_Curve",
    "m_EditorClassIdentifier",
    "m_EditorHideFlags",
    "m_Enabled",
    "m_ExtensionPtr",
    "m_GameObject",
    "m_Index",
    "m_IsArray",
    "m_IsStatic",
    "m_MetaFlag",
    "m_Name",
    "m_ObjectHideFlags",
    "m_PrefabInternal",
    "m_PrefabParentObject",
    "m_Script",
    "m_StaticEditorFlags",
    "m_Type",
    "m_Version",
    "Object",
    "pair",
    "PPtr<Component>",
    "PPtr<GameObject>",
    "PPtr<Material>",
    "PPtr<MonoBehaviour>",
    "PPtr<MonoScript>",
    "PPtr<Object>",
    "PPtr<Prefab>",
    "PPtr<Sprite>",
    "PPtr<TextAsset>",
    "PPtr<Texture>",
    "PPtr<Texture2D>",
    "PPtr<Transform>",
    "Prefab",
    "Quaternionf",
    "Rectf",
    "RectInt",
    "RectOffset",
    "second",
    "set",
    "short",
    "size",
    "SInt16",
    "SInt32",
    "SInt64",
    "SInt8",
    "staticvector",
    "string",
    "TextAsset",
    "TextMesh",
    "Texture",
    "Texture2D",
    "Transform",
    "TypelessData",
    "UInt16",
    "UInt32",
    "UInt64",
    "UInt8",
    "unsigned int",
    "unsigned long long",
    "unsigned short",
    "vector",
    "Vector2f",
    "Vector3f",
    "Vector4f",
    "m_ScriptingClassIdentifier",
    "Gradient",
    "Type*",
    "int2_storage",
    "int3_storage",
    "BoundsInt",
    "m_CorrespondingSourceObject",
    "m_PrefabInstance",
    "m_PrefabAsset",
    "FileSize",
    "Hash128",
];

/// Looks up a common-string offset.
pub fn common_string(offset: u32) -> Option<&'static str> {
    let mut pos = 0u32;
    for s in COMMON_STRINGS {
        if pos == offset {
            return Some(s);
        }
        pos += s.len() as u32 + 1;
        if pos > offset {
            return None;
        }
    }
    None
}

#[cfg(any(test, feature = "synthetic"))]
#[allow(dead_code)]
pub(crate) mod test_build {
    //! Builds TypeTree blobs for tests.
    use super::*;

    /// `(level, type, name, byte_size, meta_flag)`
    pub type N<'a> = (u8, &'a str, &'a str, i32, i32);

    /// Converts compact tuples into nodes.
    pub fn nodes(spec: &[N<'_>]) -> Vec<TypeTreeNode> {
        spec.iter()
            .enumerate()
            .map(|(i, &(level, t, n, size, meta))| TypeTreeNode {
                version: 1,
                level,
                type_flags: 0,
                type_name: t.into(),
                name: n.into(),
                byte_size: size,
                index: i as i32,
                meta_flag: meta,
                ref_type_hash: 0,
            })
            .collect()
    }

    /// Serializes nodes into the blob format (LE), using a local string buffer.
    pub fn blob(nodes: &[TypeTreeNode], format: u32) -> Vec<u8> {
        let mut strings: Vec<u8> = Vec::new();
        let mut intern = |s: &str| -> u32 {
            let off = strings.len() as u32;
            strings.extend_from_slice(s.as_bytes());
            strings.push(0);
            off
        };
        let mut body = Vec::new();
        for n in nodes {
            body.extend_from_slice(&(n.version as u16).to_le_bytes());
            body.push(n.level);
            body.push(n.type_flags as u8);
            body.extend_from_slice(&intern(&n.type_name).to_le_bytes());
            body.extend_from_slice(&intern(&n.name).to_le_bytes());
            body.extend_from_slice(&n.byte_size.to_le_bytes());
            body.extend_from_slice(&n.index.to_le_bytes());
            body.extend_from_slice(&n.meta_flag.to_le_bytes());
            if format >= 19 {
                body.extend_from_slice(&n.ref_type_hash.to_le_bytes());
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(&(nodes.len() as i32).to_le_bytes());
        out.extend_from_slice(&(strings.len() as i32).to_le_bytes());
        out.extend_from_slice(&body);
        out.extend_from_slice(&strings);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::test_build::*;
    use super::*;
    use crate::reader::Endian;

    #[test]
    fn common_string_offsets_spec_3_6() {
        for (off, s) in [
            (0, "AABB"),
            (5, "AnimationClip"),
            (19, "AnimationCurve"),
            (34, "AnimationState"),
            (49, "Array"),
            (55, "Base"),
            (76, "bool"),
            (81, "char"),
            (106, "data"),
            (155, "first"),
            (161, "float"),
            (172, "GameObject"),
        ] {
            assert_eq!(common_string(off), Some(s), "offset {off}");
        }
        assert_eq!(common_string(1), None);
        assert_eq!(common_string(1_000_000), None);
    }

    #[test]
    fn blob_roundtrip_and_children() {
        let n = nodes(&[
            (0, "Transform", "Base", -1, 0),
            (1, "PPtr<GameObject>", "m_GameObject", 12, 0),
            (2, "int", "m_FileID", 4, 0),
            (2, "SInt64", "m_PathID", 8, 0),
            (1, "Vector3f", "m_LocalPosition", 12, 0),
            (2, "float", "x", 4, 0),
        ]);
        for format in [17u32, 22] {
            let b = blob(&n, format);
            let mut r = Reader::new(&b, Endian::Little);
            let t = TypeTree::parse_blob(&mut r, format).unwrap();
            assert_eq!(r.remaining(), 0);
            assert_eq!(t.nodes(), &n[..]);
            assert_eq!(t.children(0).collect::<Vec<_>>(), vec![1, 4]);
            assert_eq!(t.children(1).collect::<Vec<_>>(), vec![2, 3]);
            assert_eq!(t.subtree_end(4), 6);
        }
    }

    #[test]
    fn common_string_flag_resolves() {
        let mut b = Vec::new();
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.push(0);
        b.push(0);
        b.extend_from_slice(&(0x8000_0000u32 | 172).to_le_bytes());
        b.extend_from_slice(&(0x8000_0000u32 | 55).to_le_bytes());
        b.extend_from_slice(&(-1i32).to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        b.extend_from_slice(&0i32.to_le_bytes());
        let t = TypeTree::parse_blob(&mut Reader::new(&b, Endian::Little), 17).unwrap();
        assert_eq!(t.nodes()[0].type_name, "GameObject");
        assert_eq!(t.nodes()[0].name, "Base");
    }

    #[test]
    fn malformed_levels_rejected() {
        let n = nodes(&[(0, "A", "a", 4, 0), (2, "B", "b", 4, 0)]);
        assert!(TypeTree::from_nodes(n).is_err());
        let b = blob(&nodes(&[(0, "A", "a", 4, 0)]), 22);
        for cut in 0..b.len() {
            assert!(TypeTree::parse_blob(&mut Reader::new(&b[..cut], Endian::Little), 22).is_err());
        }
    }

    #[test]
    fn level_255_does_not_overflow() {
        // Levels 0..=255 then one more node: `level + 1` must not overflow u8.
        let mut spec: Vec<(u8, &str, &str, i32, i32)> =
            (0..=255u8).map(|l| (l, "A", "a", -1, 0)).collect();
        spec.push((255, "int", "x", 4, 0));
        let t = TypeTree::from_nodes(nodes(&spec)).unwrap();
        assert_eq!(t.nodes().len(), 257);
        assert_eq!(t.children(254).collect::<Vec<_>>(), vec![255, 256]);
    }

    #[test]
    fn common_string_tail_offsets() {
        // AS CommonString.cs: the last entries of the table this crate carries.
        assert_eq!(common_string(1093), Some("m_CorrespondingSourceObject"));
        assert_eq!(common_string(1152), Some("FileSize"));
        assert_eq!(common_string(1161), Some("Hash128"));
    }

    #[test]
    fn legacy_tree() {
        let mut b = Vec::new();
        let node = |b: &mut Vec<u8>, t: &str, n: &str, size: i32, children: i32| {
            b.extend_from_slice(t.as_bytes());
            b.push(0);
            b.extend_from_slice(n.as_bytes());
            b.push(0);
            b.extend_from_slice(&size.to_le_bytes());
            b.extend_from_slice(&0i32.to_le_bytes()); // index
            b.extend_from_slice(&0i32.to_le_bytes()); // flags
            b.extend_from_slice(&1i32.to_le_bytes()); // version
            b.extend_from_slice(&0i32.to_le_bytes()); // meta
            b.extend_from_slice(&children.to_le_bytes());
        };
        node(&mut b, "Foo", "Base", -1, 2);
        node(&mut b, "int", "a", 4, 0);
        node(&mut b, "float", "b", 4, 0);
        let t = TypeTree::parse_legacy(&mut Reader::new(&b, Endian::Little), 11).unwrap();
        assert_eq!(t.nodes().len(), 3);
        assert_eq!(t.nodes()[2].level, 1);
        assert_eq!(t.nodes()[2].name, "b");
    }
}
