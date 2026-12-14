//! SerializedFile (`CAB-*`) parsing (spec §3).

use std::collections::HashMap;

use crate::error::{Error, Result};
use crate::reader::{Endian, Reader};
use crate::typetree::TypeTree;
use crate::value::{read_object, ReadLimits, Value};

/// Known Unity ClassIDs used for rendering (spec §5).
pub mod class_id {
    #![allow(missing_docs)]
    pub const GAME_OBJECT: i32 = 1;
    pub const COMPONENT: i32 = 2;
    pub const TRANSFORM: i32 = 4;
    pub const MATERIAL: i32 = 21;
    pub const MESH_RENDERER: i32 = 23;
    pub const RENDERER: i32 = 25;
    pub const TEXTURE: i32 = 27;
    pub const TEXTURE_2D: i32 = 28;
    pub const MESH_FILTER: i32 = 33;
    pub const MESH: i32 = 43;
    pub const RIGIDBODY: i32 = 54;
    pub const MESH_COLLIDER: i32 = 64;
    pub const BOX_COLLIDER: i32 = 65;
    pub const SKYBOX: i32 = 45;
    pub const SHADER: i32 = 48;
    pub const CUBEMAP: i32 = 89;
    pub const AVATAR: i32 = 90;
    pub const ANIMATOR: i32 = 95;
    pub const RENDER_SETTINGS: i32 = 104;
    pub const LIGHT: i32 = 108;
    pub const MONO_BEHAVIOUR: i32 = 114;
    pub const MONO_SCRIPT: i32 = 115;
    pub const SPHERE_COLLIDER: i32 = 135;
    pub const CAPSULE_COLLIDER: i32 = 136;
    pub const SKINNED_MESH_RENDERER: i32 = 137;
    pub const ASSET_BUNDLE: i32 = 142;
    pub const CHARACTER_CONTROLLER: i32 = 143;
    pub const PRELOAD_DATA: i32 = 150;
    pub const TERRAIN_COLLIDER: i32 = 154;
    pub const LIGHTMAP_SETTINGS: i32 = 157;
    /// Unity 4's LightProbes; later versions use [`LIGHT_PROBES`].
    pub const LIGHT_PROBES_LEGACY: i32 = 197;
    pub const PARTICLE_SYSTEM: i32 = 198;
    pub const PARTICLE_SYSTEM_RENDERER: i32 = 199;
    pub const REFLECTION_PROBE: i32 = 215;
    pub const LIGHT_PROBE_GROUP: i32 = 220;
    pub const RECT_TRANSFORM: i32 = 224;
    pub const LIGHT_PROBES: i32 = 258;
}

/// SerializedFile header (spec §3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SerializedHeader {
    /// Metadata size.
    pub metadata_size: u64,
    /// Declared file size.
    pub file_size: u64,
    /// Format generation (22 for 2022.3).
    pub version: u32,
    /// Absolute offset of the object data area.
    pub data_offset: u64,
    /// Endianness of metadata and object data.
    pub endian: Endian,
}

/// A `SerializedType` entry (spec §3.3).
#[derive(Debug, Clone)]
pub struct SerializedType {
    /// Unity ClassID.
    pub class_id: i32,
    /// Stripped type flag (v>=16).
    pub is_stripped: bool,
    /// Script type index (v>=17), -1 if none.
    pub script_type_index: i16,
    /// Script ID hash (MonoBehaviour / ref types).
    pub script_id: Option<[u8; 16]>,
    /// Old type hash.
    pub old_type_hash: Option<[u8; 16]>,
    /// Type tree when `enableTypeTree` is set.
    pub type_tree: Option<TypeTree>,
    /// Ref-type class name (v>=21, ref types).
    pub class_name: String,
    /// Ref-type namespace.
    pub namespace: String,
    /// Ref-type assembly name.
    pub assembly_name: String,
    /// Type dependencies (v>=21, non-ref types).
    pub type_dependencies: Vec<i32>,
}

/// An object table entry (spec §3.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectInfo {
    /// Path ID, unique within the file.
    pub path_id: i64,
    /// Absolute byte offset within this SerializedFile.
    pub byte_start: u64,
    /// Size of the object data.
    pub byte_size: u32,
    /// Type index (v>=16) or class ID (v<16).
    pub type_id: i32,
    /// Resolved ClassID.
    pub class_id: i32,
    /// Index into [`SerializedFile::types`], if resolvable.
    pub type_index: Option<usize>,
}

/// A script type reference (v>=11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptType {
    /// Index into the externals (0 = this file).
    pub local_serialized_file_index: i32,
    /// Local identifier.
    pub local_identifier_in_file: i64,
}

/// An external file reference (spec §3.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileIdentifier {
    /// Usually empty.
    pub temp_empty: String,
    /// GUID (v>=5).
    pub guid: [u8; 16],
    /// External type.
    pub kind: i32,
    /// Path, e.g. `"archive:/CAB-<hash>/CAB-<hash>"`.
    pub path: String,
}

impl FileIdentifier {
    /// The basename of the path (after the last `/`).
    pub fn file_name(&self) -> &str {
        basename(&self.path)
    }
}

pub(crate) fn basename(p: &str) -> &str {
    p.rsplit(['/', '\\']).next().unwrap_or(p)
}

/// A parsed SerializedFile. Owns its bytes.
#[derive(Debug)]
pub struct SerializedFile {
    data: Vec<u8>,
    /// Header.
    pub header: SerializedHeader,
    /// Engine version string from metadata.
    pub unity_version: String,
    /// BuildTarget.
    pub target_platform: i32,
    /// Whether type trees are present.
    pub enable_type_tree: bool,
    /// Types.
    pub types: Vec<SerializedType>,
    /// Object table.
    pub objects: Vec<ObjectInfo>,
    /// Script types.
    pub script_types: Vec<ScriptType>,
    /// Externals.
    pub externals: Vec<FileIdentifier>,
    /// Ref types (v>=20).
    pub ref_types: Vec<SerializedType>,
    /// User information string.
    pub user_information: String,
    /// Path ID -> index into `objects` (first occurrence), built at parse time.
    by_path_id: HashMap<i64, usize>,
}

/// Upper bound on up-front `Vec` reservations for metadata tables whose entries are much larger
/// in memory than their minimum encoded size.
const PREALLOC_CAP: usize = 4096;

/// Quick check telling a SerializedFile apart from raw resources (spec §3.1, AR rules).
pub fn is_serialized_file(data: &[u8]) -> bool {
    if data.len() < 16 {
        return false;
    }
    let be = |o: usize| u32::from_be_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
    let version = be(8);
    if !(1..=40).contains(&version) {
        return false;
    }
    let (meta, size) = if version >= 22 {
        if data.len() < 0x20 {
            return false;
        }
        let mut b = [0u8; 8];
        b.copy_from_slice(&data[0x18..0x20]);
        (u64::from(be(0x14)), u64::from_be_bytes(b))
    } else {
        (u64::from(be(0)), u64::from(be(4)))
    };
    meta >= 13 && size >= 29 && size == data.len() as u64
}

impl SerializedFile {
    /// Parses header and metadata (spec §3.1-§3.5).
    pub fn parse(data: Vec<u8>) -> Result<Self> {
        let mut r = Reader::new(&data, Endian::Big);
        let mut metadata_size = u64::from(r.u32()?);
        let mut file_size = u64::from(r.u32()?);
        let version = r.u32()?;
        let mut data_offset = u64::from(r.u32()?);
        if version > 22 {
            // SPEC-GAP: §3.3 v>=23 TypeTreeNodeInfoHandler is undocumented; the v22 layout is
            // assumed and malformed results surface as errors.
            tracing::warn!(
                version,
                "SerializedFile format newer than 22; parsing with v22 rules"
            );
        }
        if version == 0 || version > 40 {
            return Err(Error::UnsupportedVersion {
                what: "serialized file",
                version,
            });
        }
        let endian_byte;
        if version >= 9 {
            endian_byte = r.u8()?;
            r.bytes(3)?;
            if version >= 22 {
                metadata_size = u64::from(r.u32()?);
                file_size = r.u64()?;
                data_offset = r.u64()?;
                r.u64()?;
            }
        } else {
            let at = file_size
                .checked_sub(metadata_size)
                .ok_or_else(|| Error::malformed("metadata larger than file"))?;
            r.seek(usize::try_from(at).map_err(|_| Error::malformed("offset overflow"))?)?;
            endian_byte = r.u8()?;
        }
        let endian = if endian_byte == 0 {
            Endian::Little
        } else {
            Endian::Big
        };
        if data_offset > data.len() as u64 {
            return Err(Error::malformed("data offset beyond end of file"));
        }
        r.set_endian(endian);
        let header = SerializedHeader {
            metadata_size,
            file_size,
            version,
            data_offset,
            endian,
        };

        let unity_version = if version >= 7 {
            r.cstring()?
        } else {
            String::new()
        };
        let target_platform = if version >= 8 { r.i32()? } else { 0 };
        let enable_type_tree = if version >= 13 { r.bool()? } else { true };

        let n_types = r.count(4)?;
        // Counts are only bounded by the bytes left, so cap the up-front reservation.
        let mut types = Vec::with_capacity(n_types.min(PREALLOC_CAP));
        for _ in 0..n_types {
            types.push(read_serialized_type(
                &mut r,
                version,
                enable_type_tree,
                false,
            )?);
        }

        let big_id_enabled = if (7..14).contains(&version) {
            r.i32()?
        } else {
            0
        };

        let n_objects = r.count(12)?;
        let mut objects = Vec::with_capacity(n_objects);
        for _ in 0..n_objects {
            let path_id = if big_id_enabled != 0 {
                r.i64()?
            } else if version < 14 {
                i64::from(r.i32()?)
            } else {
                r.align(4)?;
                r.i64()?
            };
            let byte_start = if version >= 22 {
                let v = r.i64()?;
                u64::try_from(v).map_err(|_| Error::malformed("negative byteStart"))?
            } else {
                u64::from(r.u32()?)
            };
            let byte_start = byte_start
                .checked_add(data_offset)
                .ok_or_else(|| Error::malformed("byteStart overflow"))?;
            let byte_size = r.u32()?;
            let type_id = r.i32()?;
            let mut class_id = type_id;
            if version < 16 {
                class_id = i32::from(r.u16()?);
            }
            if version < 11 {
                r.u16()?;
            }
            if (11..17).contains(&version) {
                r.i16()?;
            }
            if version == 15 || version == 16 {
                r.u8()?;
            }
            let type_index = if version >= 16 {
                let idx = usize::try_from(type_id).ok().filter(|&i| i < types.len());
                match idx {
                    Some(i) => class_id = types[i].class_id,
                    None => {
                        return Err(Error::malformed(format!(
                            "object {path_id} has type index {type_id} out of range"
                        )))
                    }
                }
                idx
            } else {
                // AS SerializedFile.cs: v<16 finds the type by `typeID` (negative for script
                // types), not by the u16 `classID` field.
                types.iter().position(|t| t.class_id == type_id)
            };
            if byte_start.saturating_add(u64::from(byte_size)) > data.len() as u64 {
                return Err(Error::malformed(format!(
                    "object {path_id} data [{byte_start}+{byte_size}] outside file"
                )));
            }
            objects.push(ObjectInfo {
                path_id,
                byte_start,
                byte_size,
                type_id,
                class_id,
                type_index,
            });
        }

        let mut script_types = Vec::new();
        if version >= 11 {
            let n = r.count(8)?;
            for _ in 0..n {
                let local_serialized_file_index = r.i32()?;
                let local_identifier_in_file = if version < 14 {
                    i64::from(r.i32()?)
                } else {
                    r.align(4)?;
                    r.i64()?
                };
                script_types.push(ScriptType {
                    local_serialized_file_index,
                    local_identifier_in_file,
                });
            }
        }

        let n_ext = r.count(1)?;
        let mut externals = Vec::with_capacity(n_ext.min(PREALLOC_CAP));
        for _ in 0..n_ext {
            let temp_empty = if version >= 6 {
                r.cstring()?
            } else {
                String::new()
            };
            let (guid, kind) = if version >= 5 {
                (r.array::<16>()?, r.i32()?)
            } else {
                ([0; 16], 0)
            };
            let path = r.cstring()?;
            externals.push(FileIdentifier {
                temp_empty,
                guid,
                kind,
                path,
            });
        }

        let mut ref_types = Vec::new();
        if version >= 20 {
            let n = r.count(4)?;
            for _ in 0..n {
                ref_types.push(read_serialized_type(
                    &mut r,
                    version,
                    enable_type_tree,
                    true,
                )?);
            }
        }
        let user_information = if version >= 5 {
            r.cstring()?
        } else {
            String::new()
        };

        let mut by_path_id = HashMap::with_capacity(objects.len());
        for (i, o) in objects.iter().enumerate() {
            by_path_id.entry(o.path_id).or_insert(i);
        }

        tracing::debug!(
            version,
            types = types.len(),
            objects = objects.len(),
            externals = externals.len(),
            "parsed SerializedFile"
        );
        Ok(Self {
            data,
            header,
            unity_version,
            target_platform,
            enable_type_tree,
            types,
            objects,
            script_types,
            externals,
            ref_types,
            user_information,
            by_path_id,
        })
    }

    /// Raw bytes of the whole file.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Finds an object by path ID.
    pub fn object(&self, path_id: i64) -> Option<&ObjectInfo> {
        // `objects` is a public field, so the index is only trusted when it still agrees.
        self.by_path_id
            .get(&path_id)
            .and_then(|&i| self.objects.get(i))
            .filter(|o| o.path_id == path_id)
            .or_else(|| self.objects.iter().find(|o| o.path_id == path_id))
    }

    /// Raw bytes of an object.
    pub fn object_bytes(&self, obj: &ObjectInfo) -> &[u8] {
        // Bounds were validated during parse.
        &self.data[obj.byte_start as usize..(obj.byte_start + u64::from(obj.byte_size)) as usize]
    }

    /// Type tree for an object, if present.
    pub fn type_tree(&self, obj: &ObjectInfo) -> Option<&TypeTree> {
        obj.type_index
            .and_then(|i| self.types.get(i))
            .and_then(|t| t.type_tree.as_ref())
            .filter(|t| !t.nodes().is_empty())
    }

    /// Decodes an object through its type tree (spec §4).
    pub fn read_value(&self, obj: &ObjectInfo, limits: &ReadLimits) -> Result<Value> {
        let tree = self.type_tree(obj).ok_or(Error::NoTypeTree {
            class_id: obj.class_id,
        })?;
        // SPEC-GAP: §6 hard-coded (no type tree) layouts are not implemented as a fallback.
        let end = (obj.byte_start + u64::from(obj.byte_size)) as usize;
        let mut r = Reader::new(&self.data[..end], self.header.endian);
        r.seek(obj.byte_start as usize)?;
        let v = read_object(tree, &mut r, limits)?;
        let consumed = r.position() - obj.byte_start as usize;
        if consumed != obj.byte_size as usize {
            tracing::warn!(
                path_id = obj.path_id,
                class_id = obj.class_id,
                consumed,
                expected = obj.byte_size,
                "type tree read size mismatch"
            );
        }
        Ok(v)
    }
}

fn read_serialized_type(
    r: &mut Reader<'_>,
    version: u32,
    enable_type_tree: bool,
    is_ref_type: bool,
) -> Result<SerializedType> {
    let class_id = r.i32()?;
    let is_stripped = if version >= 16 { r.bool()? } else { false };
    let script_type_index = if version >= 17 { r.i16()? } else { -1 };
    let mut script_id = None;
    let mut old_type_hash = None;
    if version >= 13 {
        if (is_ref_type && script_type_index >= 0)
            || (version < 16 && class_id < 0)
            || (version >= 16 && class_id == 114)
        {
            script_id = Some(r.array::<16>()?);
        }
        old_type_hash = Some(r.array::<16>()?);
    }
    let mut t = SerializedType {
        class_id,
        is_stripped,
        script_type_index,
        script_id,
        old_type_hash,
        type_tree: None,
        class_name: String::new(),
        namespace: String::new(),
        assembly_name: String::new(),
        type_dependencies: Vec::new(),
    };
    if enable_type_tree {
        t.type_tree = Some(if version >= 12 || version == 10 {
            TypeTree::parse_blob(r, version)?
        } else {
            TypeTree::parse_legacy(r, version)?
        });
        if version >= 21 {
            if is_ref_type {
                t.class_name = r.cstring()?;
                t.namespace = r.cstring()?;
                t.assembly_name = r.cstring()?;
            } else {
                let n = r.count(4)?;
                for _ in 0..n {
                    t.type_dependencies.push(r.i32()?);
                }
            }
        }
    }
    Ok(t)
}

#[cfg(any(test, feature = "synthetic"))]
pub(crate) mod test_build {
    //! Builds v22 SerializedFiles in memory for tests.
    use crate::typetree::{test_build::blob, TypeTree};

    /// One type and its objects.
    pub struct TypeSpec<'a> {
        /// ClassID.
        pub class_id: i32,
        /// Tree.
        pub tree: &'a TypeTree,
    }

    /// `(path_id, type_index, data)`
    pub type Obj = (i64, usize, Vec<u8>);

    /// Builds a little-endian v22 SerializedFile.
    pub fn build(types: &[TypeSpec<'_>], objects: &[Obj], externals: &[&str]) -> Vec<u8> {
        let mut m = Vec::new();
        m.extend_from_slice(b"2022.3.22f1\0");
        m.extend_from_slice(&19i32.to_le_bytes());
        m.push(1);
        m.extend_from_slice(&(types.len() as i32).to_le_bytes());
        for t in types {
            m.extend_from_slice(&t.class_id.to_le_bytes());
            m.push(0);
            m.extend_from_slice(&(-1i16).to_le_bytes());
            if t.class_id == 114 {
                m.extend_from_slice(&[0; 16]);
            }
            m.extend_from_slice(&[0; 16]);
            m.extend_from_slice(&blob(t.tree.nodes(), 22));
            m.extend_from_slice(&0i32.to_le_bytes());
        }
        m.extend_from_slice(&(objects.len() as i32).to_le_bytes());
        // Header is 0x30 bytes; metadata starts there, alignment is relative to file start.
        let base = 0x30;
        let mut offsets = Vec::new();
        let mut off = 0u64;
        for (_, _, d) in objects {
            offsets.push(off);
            off += d.len() as u64;
            off = (off + 7) & !7;
        }
        for ((pid, ti, d), o) in objects.iter().zip(&offsets) {
            while (base + m.len()) % 4 != 0 {
                m.push(0);
            }
            m.extend_from_slice(&pid.to_le_bytes());
            m.extend_from_slice(&(*o as i64).to_le_bytes());
            m.extend_from_slice(&(d.len() as u32).to_le_bytes());
            m.extend_from_slice(&(*ti as i32).to_le_bytes());
        }
        m.extend_from_slice(&0i32.to_le_bytes()); // scripts
        m.extend_from_slice(&(externals.len() as i32).to_le_bytes());
        for e in externals {
            m.push(0);
            m.extend_from_slice(&[0; 16]);
            m.extend_from_slice(&0i32.to_le_bytes());
            m.extend_from_slice(e.as_bytes());
            m.push(0);
        }
        m.extend_from_slice(&0i32.to_le_bytes()); // ref types
        m.push(0); // user info
        let mut data_offset = (base + m.len()) as u64;
        data_offset = (data_offset + 15) & !15;
        let mut out = Vec::new();
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&22u32.to_be_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(m.len() as u32).to_be_bytes());
        let fsize_pos = out.len();
        out.extend_from_slice(&0u64.to_be_bytes());
        out.extend_from_slice(&data_offset.to_be_bytes());
        out.extend_from_slice(&0u64.to_be_bytes());
        out.extend_from_slice(&m);
        out.resize(data_offset as usize, 0);
        for ((_, _, d), o) in objects.iter().zip(&offsets) {
            out.resize((data_offset + o) as usize, 0);
            out.extend_from_slice(d);
        }
        let len = out.len() as u64;
        out[fsize_pos..fsize_pos + 8].copy_from_slice(&len.to_be_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::test_build::{build, TypeSpec};
    use super::*;
    use crate::typetree::test_build::nodes;
    use crate::value::test_write::write_object;
    use crate::value::Object;

    #[test]
    fn spec_8_serialized_header_vector() {
        // §8 synthetic v22 header followed by the start of metadata.
        let mut v = vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x16, 0, 0, 0, 0];
        v.extend_from_slice(&[0, 0, 0, 0]);
        v.extend_from_slice(&[0, 0, 0x12, 0x34]);
        v.extend_from_slice(&[0, 0, 0, 0, 0, 1, 0, 0]);
        v.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x20, 0]);
        v.extend_from_slice(&[0; 8]);
        assert_eq!(v.len(), 0x30);
        v.extend_from_slice(b"2022.3.22f1\0");
        assert_eq!(v.len(), 0x3C);
        v.extend_from_slice(&[0x13, 0, 0, 0]);
        v.push(1);
        assert_eq!(v.len(), 0x41);
        // Then zero types, zero objects, zero scripts, zero externals, zero ref types, user info.
        v.extend_from_slice(&[0; 20]);
        v.push(0);
        v.resize(0x2000, 0);
        let f = SerializedFile::parse(v).unwrap();
        assert_eq!(f.header.version, 22);
        assert_eq!(f.header.endian, Endian::Little);
        assert_eq!(f.header.metadata_size, 0x1234);
        assert_eq!(f.header.file_size, 0x10000);
        assert_eq!(f.header.data_offset, 0x2000);
        assert_eq!(f.unity_version, "2022.3.22f1");
        assert_eq!(f.target_platform, 19);
        assert!(f.enable_type_tree);
        assert!(f.objects.is_empty());
    }

    #[test]
    fn v15_script_object_resolves_type_by_type_id() {
        // §3.4 / AS SerializedFile.cs: for v<16 the type is found by `typeID` (negative for
        // script types), while the u16 `classID` field carries 114.
        let mut m = Vec::new();
        m.extend_from_slice(b"5.0.0f4\0");
        m.extend_from_slice(&19i32.to_le_bytes());
        m.push(0); // enableTypeTree
        m.extend_from_slice(&2i32.to_le_bytes());
        m.extend_from_slice(&114i32.to_le_bytes());
        m.extend_from_slice(&[0; 16]); // oldTypeHash
        m.extend_from_slice(&(-1i32).to_le_bytes());
        m.extend_from_slice(&[0; 32]); // scriptID + oldTypeHash
        m.extend_from_slice(&1i32.to_le_bytes());
        while (20 + m.len()) % 4 != 0 {
            m.push(0);
        }
        m.extend_from_slice(&7i64.to_le_bytes());
        m.extend_from_slice(&0u32.to_le_bytes()); // byteStart
        m.extend_from_slice(&4u32.to_le_bytes()); // byteSize
        m.extend_from_slice(&(-1i32).to_le_bytes()); // typeID
        m.extend_from_slice(&114u16.to_le_bytes()); // classID
        m.extend_from_slice(&0i16.to_le_bytes()); // scriptTypeIndex
        m.push(0); // stripped
        m.extend_from_slice(&0i32.to_le_bytes()); // scripts
        m.extend_from_slice(&0i32.to_le_bytes()); // externals
        m.push(0); // userInformation
        let data_offset = (20 + m.len() + 15) & !15;
        let mut v = Vec::new();
        v.extend_from_slice(&(m.len() as u32).to_be_bytes());
        v.extend_from_slice(&((data_offset + 4) as u32).to_be_bytes());
        v.extend_from_slice(&15u32.to_be_bytes());
        v.extend_from_slice(&(data_offset as u32).to_be_bytes());
        v.extend_from_slice(&[0; 4]);
        v.extend_from_slice(&m);
        v.resize(data_offset + 4, 0);
        let f = SerializedFile::parse(v).unwrap();
        assert_eq!(f.objects.len(), 1);
        assert_eq!(f.objects[0].class_id, 114);
        assert_eq!(f.objects[0].type_id, -1);
        assert_eq!(f.objects[0].type_index, Some(1));
        assert_eq!(f.object(7).map(|o| o.byte_size), Some(4));
        assert!(f.object(8).is_none());
    }

    #[test]
    fn build_parse_read_roundtrip() {
        let tree = TypeTree::from_nodes(nodes(&[
            (0, "Thing", "Base", -1, 0),
            (1, "int", "m_A", 4, 0),
            (1, "float", "m_B", 4, 0),
        ]))
        .unwrap();
        let v = Value::Object(Object {
            type_name: "Thing".into(),
            fields: vec![
                ("m_A".into(), Value::Int(-3)),
                ("m_B".into(), Value::Float(2.5)),
            ],
        });
        let data = write_object(&tree, &v);
        let file = build(
            &[TypeSpec {
                class_id: 1,
                tree: &tree,
            }],
            &[(1, 0, data.clone()), (-5, 0, data)],
            &["archive:/CAB-other/CAB-other"],
        );
        assert!(is_serialized_file(&file));
        let f = SerializedFile::parse(file.clone()).unwrap();
        assert_eq!(f.objects.len(), 2);
        assert_eq!(f.objects[1].path_id, -5);
        assert_eq!(f.objects[0].class_id, 1);
        assert_eq!(f.externals[0].file_name(), "CAB-other");
        let o = *f.object(-5).unwrap();
        assert_eq!(f.read_value(&o, &ReadLimits::default()).unwrap(), v);

        for cut in [0, 10, 0x30, 0x50, 0x80] {
            assert!(SerializedFile::parse(file[..cut.min(file.len())].to_vec()).is_err());
        }
        assert!(!is_serialized_file(&file[..file.len() - 1]));
        assert!(!is_serialized_file(b"not a serialized file at all"));
    }
}
