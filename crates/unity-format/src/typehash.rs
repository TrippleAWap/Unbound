//! Unity's per-type hashes in SerializedFile type entries (vrc-avatar-mcp addition).
//!
//! Worked out against a Unity 2022.3.22f1 bundle; every type entry in it matches:
//! - Built-in class `old_type_hash`: [`type_tree_hash`], MD4 over each node in pre-order of
//!   type name, field name (UTF-8, no terminator), then `byte_size`, `type_flags`, `version`
//!   and `meta_flag & 0x4000` as little-endian i32.
//! - MonoBehaviour `script_id`: [`script_id`], MD4 of class name + namespace + assembly file
//!   name (e.g. `"PipelineManager" "VRC.Core" "VRCCore-Editor.dll"`, concatenated).
//! - MonoBehaviour `old_type_hash`, which is also the MonoScript's `m_PropertiesHash`:
//!   [`script_properties_hash`], the same MD4 stream as `script_id` continued with the
//!   [`type_tree_hash`] node bytes of the script's full tree (MonoBehaviour header included).

use crate::typetree::{TypeTreeNode, ALIGN_BYTES};

/// Unity's built-in class type hash.
pub fn type_tree_hash(nodes: &[TypeTreeNode]) -> [u8; 16] {
    let mut h = Md4::new();
    hash_nodes(&mut h, nodes);
    h.finish()
}

/// Unity's script ID of a MonoBehaviour type.
pub fn script_id(class_name: &str, namespace: &str, assembly: &str) -> [u8; 16] {
    let mut h = Md4::new();
    hash_script(&mut h, class_name, namespace, assembly);
    h.finish()
}

/// The local file ID of a DLL MonoScript, as `m_Script: {fileID: …}` in YAML refers to it
/// (Unity's `FileIDUtil`): the first four bytes of MD4(`"s\0\0\0"` + namespace + class name),
/// little-endian.
pub fn script_file_id(namespace: &str, class_name: &str) -> i32 {
    let mut h = Md4::new();
    h.update(b"s\0\0\0");
    h.update(namespace.as_bytes());
    h.update(class_name.as_bytes());
    let d = h.finish();
    i32::from_le_bytes([d[0], d[1], d[2], d[3]])
}

/// Unity's properties hash of a MonoBehaviour type (its `old_type_hash`).
pub fn script_properties_hash(
    class_name: &str,
    namespace: &str,
    assembly: &str,
    nodes: &[TypeTreeNode],
) -> [u8; 16] {
    let mut h = Md4::new();
    hash_script(&mut h, class_name, namespace, assembly);
    hash_nodes(&mut h, nodes);
    h.finish()
}

fn hash_script(h: &mut Md4, class_name: &str, namespace: &str, assembly: &str) {
    h.update(class_name.as_bytes());
    h.update(namespace.as_bytes());
    h.update(assembly.as_bytes());
}

fn hash_nodes(h: &mut Md4, nodes: &[TypeTreeNode]) {
    for n in nodes {
        h.update(n.type_name.as_bytes());
        h.update(n.name.as_bytes());
        h.update(&n.byte_size.to_le_bytes());
        h.update(&n.type_flags.to_le_bytes());
        h.update(&n.version.to_le_bytes());
        h.update(&(n.meta_flag & ALIGN_BYTES).to_le_bytes());
    }
}

/// MD4 (RFC 1320). Not for security: Unity uses it as a content hash.
pub struct Md4 {
    state: [u32; 4],
    buf: [u8; 64],
    buf_len: usize,
    len: u64,
}

impl Default for Md4 {
    fn default() -> Self {
        Self::new()
    }
}

impl Md4 {
    /// A fresh hasher.
    pub fn new() -> Self {
        Md4 {
            state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476],
            buf: [0; 64],
            buf_len: 0,
            len: 0,
        }
    }

    /// Appends bytes.
    pub fn update(&mut self, mut data: &[u8]) {
        self.len = self.len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len < 64 {
                return;
            }
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        let (blocks, rest) = data.as_chunks::<64>();
        for block in blocks {
            self.compress(block);
        }
        self.buf[..rest.len()].copy_from_slice(rest);
        self.buf_len = rest.len();
    }

    /// The 16-byte digest.
    pub fn finish(mut self) -> [u8; 16] {
        let bits = self.len.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buf_len != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_le_bytes());
        let mut out = [0u8; 16];
        for (i, w) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut x = [0u32; 16];
        for (w, b) in x.iter_mut().zip(block.as_chunks::<4>().0) {
            *w = u32::from_le_bytes(*b);
        }
        let [mut a, mut b, mut c, mut d] = self.state;
        let f = |x: u32, y: u32, z: u32| (x & y) | (!x & z);
        let g = |x: u32, y: u32, z: u32| (x & y) | (x & z) | (y & z);
        let h = |x: u32, y: u32, z: u32| x ^ y ^ z;
        // Round 1: words in order.
        for i in (0..16).step_by(4) {
            a = a.wrapping_add(f(b, c, d)).wrapping_add(x[i]).rotate_left(3);
            d = d
                .wrapping_add(f(a, b, c))
                .wrapping_add(x[i + 1])
                .rotate_left(7);
            c = c
                .wrapping_add(f(d, a, b))
                .wrapping_add(x[i + 2])
                .rotate_left(11);
            b = b
                .wrapping_add(f(c, d, a))
                .wrapping_add(x[i + 3])
                .rotate_left(19);
        }
        // Round 2: words by column.
        const K2: u32 = 0x5a82_7999;
        for i in 0..4 {
            a = a
                .wrapping_add(g(b, c, d))
                .wrapping_add(x[i])
                .wrapping_add(K2)
                .rotate_left(3);
            d = d
                .wrapping_add(g(a, b, c))
                .wrapping_add(x[i + 4])
                .wrapping_add(K2)
                .rotate_left(5);
            c = c
                .wrapping_add(g(d, a, b))
                .wrapping_add(x[i + 8])
                .wrapping_add(K2)
                .rotate_left(9);
            b = b
                .wrapping_add(g(c, d, a))
                .wrapping_add(x[i + 12])
                .wrapping_add(K2)
                .rotate_left(13);
        }
        // Round 3: words in bit-reversed order.
        const K3: u32 = 0x6ed9_eba1;
        for i in [0, 2, 1, 3] {
            a = a
                .wrapping_add(h(b, c, d))
                .wrapping_add(x[i])
                .wrapping_add(K3)
                .rotate_left(3);
            d = d
                .wrapping_add(h(a, b, c))
                .wrapping_add(x[i + 8])
                .wrapping_add(K3)
                .rotate_left(9);
            c = c
                .wrapping_add(h(d, a, b))
                .wrapping_add(x[i + 4])
                .wrapping_add(K3)
                .rotate_left(11);
            b = b
                .wrapping_add(h(c, d, a))
                .wrapping_add(x[i + 12])
                .wrapping_add(K3)
                .rotate_left(15);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn md4(data: &[u8]) -> String {
        let mut h = Md4::new();
        h.update(data);
        hex(&h.finish())
    }

    #[test]
    fn md4_rfc1320_vectors() {
        assert_eq!(md4(b""), "31d6cfe0d16ae931b73c59d7e0c089c0");
        assert_eq!(md4(b"a"), "bde52cb31de33e46245e05fbdbd6fb24");
        assert_eq!(md4(b"abc"), "a448017aaf21d8525fc10ae87aa6729d");
        assert_eq!(md4(b"message digest"), "d9130a8164549fe818874806e1c7014b");
        assert_eq!(
            md4(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            ),
            "e33b4ddc9c38f2199c3e7b164fcc0536"
        );
    }

    #[test]
    fn md4_split_updates_match_one_shot() {
        let data: Vec<u8> = (0..300u32).map(|i| i as u8).collect();
        // Splits shorter and longer than a block, so whole blocks are hashed both from the
        // buffer and straight from the input.
        for size in [1, 7, 63, 64, 65, 129] {
            let mut h = Md4::new();
            for chunk in data.chunks(size) {
                h.update(chunk);
            }
            assert_eq!(hex(&h.finish()), md4(&data), "chunks of {size}");
        }
    }

    #[test]
    fn script_file_ids_match_unity() {
        // `m_Script` file IDs in a VRChat SDK 3.10 avatar prefab.
        assert_eq!(
            script_file_id("VRC.SDK3.Avatars.Components", "VRCAvatarDescriptor"),
            542108242
        );
        assert_eq!(script_file_id("VRC.Core", "PipelineManager"), -1427037861);
    }

    #[test]
    fn script_ids_match_unity() {
        // From a Unity 2022.3.22f1 build with VRChat SDK 3.10.7.
        assert_eq!(
            hex(&script_id(
                "PipelineManager",
                "VRC.Core",
                "VRCCore-Editor.dll"
            )),
            "223e24e4337e1158e0d042d7848d4b12"
        );
        assert_eq!(
            hex(&script_id(
                "VRCAvatarDescriptor",
                "VRC.SDK3.Avatars.Components",
                "VRCSDK3A.dll"
            )),
            "91784a14121bf7d0e7999b7776b4a379"
        );
        assert_eq!(
            hex(&script_id("VRCTestMarker", "VRC.SDK3", "VRCSDKBase.dll")),
            "869ab16330b7ad37b7d619e485943437"
        );
    }
}
