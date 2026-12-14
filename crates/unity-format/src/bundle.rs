//! UnityFS bundle container (spec §2).

use crate::compression::{decompress, CompressionType};
use crate::error::{Error, Result};
use crate::reader::{Endian, Reader};
use crate::version::UnityVersion;
use crate::LoadOptions;

/// `ArchiveFlags` bits (spec §2.2).
pub mod archive_flags {
    /// Compression of the blocks-info blob.
    pub const COMPRESSION_MASK: u32 = 0x3F;
    /// The directory is inside the blocks-info blob.
    pub const BLOCKS_AND_DIRECTORY_COMBINED: u32 = 0x40;
    /// The blocks-info blob sits at the end of the file.
    pub const BLOCKS_INFO_AT_END: u32 = 0x80;
    /// Legacy web-plugin compatibility.
    pub const OLD_WEB_PLUGIN_COMPAT: u32 = 0x100;
    /// New meaning (engine >= 2020.3.34 / 2021.3.2 / 2022.1.1): pad to 16 before data blocks.
    pub const BLOCK_INFO_NEED_PADDING_AT_START: u32 = 0x200;
    /// Old meaning of `0x200`: UnityCN encryption.
    pub const OLD_USES_ENCRYPTION: u32 = 0x200;
    /// New UnityCN encryption bits.
    pub const NEW_USES_ENCRYPTION: u32 = 0x1400;
}

/// `StorageBlockFlags` bits.
pub mod block_flags {
    /// Compression of the block.
    pub const COMPRESSION_MASK: u16 = 0x3F;
    /// Streamed block.
    pub const STREAMED: u16 = 0x40;
}

/// Directory node flags (spec §2.3).
pub mod node_flags {
    /// Directory entry.
    pub const DIRECTORY: u32 = 1;
    /// Deleted entry.
    pub const DELETED: u32 = 2;
    /// Entry is a SerializedFile.
    pub const SERIALIZED_FILE: u32 = 4;
}

/// How to interpret archive flag `0x200` (spec §2.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArchiveFlagRule {
    /// Decide from the engine version in the header; unparsable versions use the new rule.
    #[default]
    Auto,
    /// Always the new meaning (`0x200` = padding).
    New,
    /// Always the old meaning (`0x200` = encryption).
    Old,
}

/// Parsed UnityFS header (spec §2.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleHeader {
    /// `"UnityFS"` (or `"UnityWeb"` / `"UnityRaw"` for v6).
    pub signature: String,
    /// Archive format version (8 for 2022.3).
    pub version: u32,
    /// "Player" version string, usually `"5.x.x"`.
    pub unity_version: String,
    /// Engine revision, e.g. `"2022.3.22f1"`.
    pub unity_revision: String,
    /// Declared bundle size (informational only).
    pub size: i64,
    /// Compressed size of the blocks-info blob.
    pub compressed_blocks_info_size: u32,
    /// Uncompressed size of the blocks-info blob.
    pub uncompressed_blocks_info_size: u32,
    /// Raw archive flags.
    pub flags: u32,
}

/// One storage block entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageBlock {
    /// Decompressed size.
    pub uncompressed_size: u32,
    /// Size in the file.
    pub compressed_size: u32,
    /// `StorageBlockFlags`.
    pub flags: u16,
}

/// One directory node: a slice of the concatenated uncompressed block stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryNode {
    /// Offset into the uncompressed stream.
    pub offset: u64,
    /// Size in bytes.
    pub size: u64,
    /// Node flags.
    pub flags: u32,
    /// Path, e.g. `"CAB-<hash>"`.
    pub path: String,
}

impl DirectoryNode {
    /// True when the SerializedFile flag (`0x4`) is set.
    pub fn is_serialized_file_flag(&self) -> bool {
        self.flags & node_flags::SERIALIZED_FILE != 0
    }
}

#[derive(Debug, Clone, Copy)]
struct BlockSpan {
    file_offset: usize,
    stream_offset: u64,
    block: StorageBlock,
}

/// A parsed UnityFS archive. Owns the raw file bytes; node data is decompressed on demand.
#[derive(Debug)]
pub struct UnityFsBundle {
    data: Vec<u8>,
    header: BundleHeader,
    blocks: Vec<BlockSpan>,
    nodes: Vec<DirectoryNode>,
    total_uncompressed: u64,
}

impl UnityFsBundle {
    /// Parses the header, blocks info and directory. Data blocks are not decompressed yet.
    pub fn parse(data: Vec<u8>, opts: &LoadOptions) -> Result<Self> {
        let mut r = Reader::new(&data, Endian::Big);
        let signature = r.cstring()?;
        let legacy_fs = match signature.as_str() {
            "UnityFS" => false,
            "UnityWeb" | "UnityRaw" => true,
            _ => return Err(Error::UnsupportedSignature(signature)),
        };
        let version = r.u32()?;
        if version < 6 {
            // SPEC-GAP: §2.6 legacy UnityWeb/UnityRaw (< v6) layout is not implemented; not used by 2022.3.
            return Err(Error::UnsupportedVersion {
                what: "bundle",
                version,
            });
        }
        if version > 9 {
            tracing::warn!(
                version,
                "bundle archive version newer than known; parsing as v9"
            );
        }
        let unity_version = r.cstring()?;
        let unity_revision = r.cstring()?;
        let size = r.i64()?;
        let compressed_blocks_info_size = r.u32()?;
        let uncompressed_blocks_info_size = r.u32()?;
        let flags = r.u32()?;
        if legacy_fs {
            r.u8()?;
        }
        let header = BundleHeader {
            signature,
            version,
            unity_version,
            unity_revision,
            size,
            compressed_blocks_info_size,
            uncompressed_blocks_info_size,
            flags,
        };
        let engine = UnityVersion::parse(&header.unity_revision);

        // §2.1: v>=7 aligns to 16; UPy also aligns for 2019.4.15+ even when the header says v6.
        let upy_2019 =
            engine.is_some_and(|v| v.major == 2019 && v >= UnityVersion::new(2019, 4, 15));
        if version >= 7 || upy_2019 {
            r.align(16)?;
        }

        let new_flags = match opts.archive_flag_rule {
            ArchiveFlagRule::New => true,
            ArchiveFlagRule::Old => false,
            // SPEC-GAP: §2.2 a stripped/unparsable engine version defaults to the new rule.
            ArchiveFlagRule::Auto => engine.is_none_or(|v| v.uses_new_archive_flags()),
        };
        let enc_mask = if new_flags {
            archive_flags::NEW_USES_ENCRYPTION
        } else {
            archive_flags::OLD_USES_ENCRYPTION
        };
        if flags & enc_mask != 0 {
            return Err(Error::Encrypted(flags));
        }
        if flags & archive_flags::BLOCKS_AND_DIRECTORY_COMBINED == 0 {
            // SPEC-GAP: §2.2 neither reference reader handles a separate directory blob.
            return Err(Error::malformed(
                "UnityFS without BlocksAndDirectoryInfoCombined (0x40) is not supported",
            ));
        }

        let csize = compressed_blocks_info_size as usize;
        let usize_ = uncompressed_blocks_info_size as usize;
        if usize_ as u64 > opts.max_decompressed_size {
            return Err(Error::limit(
                "blocks info larger than max_decompressed_size",
            ));
        }
        let info_compressed = if flags & archive_flags::BLOCKS_INFO_AT_END != 0 {
            let start = data
                .len()
                .checked_sub(csize)
                .ok_or_else(|| Error::malformed("blocks info larger than file"))?;
            &data[start..]
        } else {
            r.bytes(csize)?
        };
        let info = decompress(
            CompressionType::from_flags(flags & archive_flags::COMPRESSION_MASK)?,
            info_compressed,
            usize_,
        )?;
        if new_flags && flags & archive_flags::BLOCK_INFO_NEED_PADDING_AT_START != 0 {
            r.align(16)?;
        }
        let data_start = r.position();

        let (raw_blocks, nodes) = parse_blocks_info(&info, version)?;

        let mut blocks = Vec::with_capacity(raw_blocks.len());
        let mut file_off = data_start;
        let mut stream_off = 0u64;
        for block in raw_blocks {
            let end = file_off
                .checked_add(block.compressed_size as usize)
                .filter(|&e| e <= data.len())
                .ok_or_else(|| Error::malformed("storage block extends past end of file"))?;
            blocks.push(BlockSpan {
                file_offset: file_off,
                stream_offset: stream_off,
                block,
            });
            file_off = end;
            stream_off += block.uncompressed_size as u64;
        }
        if stream_off > opts.max_decompressed_size {
            return Err(Error::limit(format!(
                "bundle decompresses to {stream_off} bytes, above max_decompressed_size"
            )));
        }
        let mut node_total = 0u64;
        for n in &nodes {
            if n.offset.checked_add(n.size).is_none_or(|e| e > stream_off) {
                return Err(Error::malformed(format!(
                    "node {:?} range exceeds block stream ({stream_off} bytes)",
                    n.path
                )));
            }
            node_total = node_total.saturating_add(n.size);
        }
        // Nodes partition the stream. Overlapping nodes would let a small directory multiply
        // the memory `read_all_nodes` needs far beyond `max_decompressed_size`.
        if node_total > stream_off {
            return Err(Error::malformed(format!(
                "directory nodes cover {node_total} bytes of a {stream_off}-byte block stream"
            )));
        }
        tracing::debug!(
            blocks = blocks.len(),
            nodes = nodes.len(),
            total = stream_off,
            "parsed UnityFS"
        );
        Ok(Self {
            data,
            header,
            blocks,
            nodes,
            total_uncompressed: stream_off,
        })
    }

    /// The parsed header.
    pub fn header(&self) -> &BundleHeader {
        &self.header
    }

    /// Storage blocks in stream order.
    pub fn blocks(&self) -> impl ExactSizeIterator<Item = &StorageBlock> {
        self.blocks.iter().map(|b| &b.block)
    }

    /// Directory nodes.
    pub fn nodes(&self) -> &[DirectoryNode] {
        &self.nodes
    }

    /// Total size of the uncompressed block stream.
    pub fn total_uncompressed_size(&self) -> u64 {
        self.total_uncompressed
    }

    fn decompress_block(&self, b: &BlockSpan) -> Result<Vec<u8>> {
        let src = &self.data[b.file_offset..b.file_offset + b.block.compressed_size as usize];
        let kind =
            CompressionType::from_flags(u32::from(b.block.flags & block_flags::COMPRESSION_MASK))?;
        decompress(kind, src, b.block.uncompressed_size as usize)
    }

    /// Decompresses only the blocks covering `node` and returns its bytes.
    pub fn read_node(&self, node: &DirectoryNode) -> Result<Vec<u8>> {
        let start = node.offset;
        let end = node
            .offset
            .checked_add(node.size)
            .filter(|&e| e <= self.total_uncompressed)
            .ok_or_else(|| Error::malformed("node range exceeds block stream"))?;
        let mut out = Vec::with_capacity(node.size as usize);
        for b in &self.blocks {
            let bs = b.stream_offset;
            let be = bs + b.block.uncompressed_size as u64;
            if be <= start || bs >= end {
                continue;
            }
            let dec = self.decompress_block(b)?;
            let from = (start.max(bs) - bs) as usize;
            let to = (end.min(be) - bs) as usize;
            out.extend_from_slice(&dec[from..to]);
        }
        if out.len() as u64 != node.size {
            return Err(Error::malformed("node data shorter than declared"));
        }
        Ok(out)
    }

    /// Decompresses every block once and returns the bytes of each node, in directory order.
    pub fn read_all_nodes(&self) -> Result<Vec<Vec<u8>>> {
        let mut outs: Vec<Vec<u8>> = self
            .nodes
            .iter()
            .map(|n| Vec::with_capacity(n.size as usize))
            .collect();
        for b in &self.blocks {
            let bs = b.stream_offset;
            let be = bs + b.block.uncompressed_size as u64;
            let touching: Vec<usize> = self
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| n.offset < be && n.offset + n.size > bs)
                .map(|(i, _)| i)
                .collect();
            if touching.is_empty() {
                continue;
            }
            let dec = self.decompress_block(b)?;
            for i in touching {
                let n = &self.nodes[i];
                let from = (n.offset.max(bs) - bs) as usize;
                let to = ((n.offset + n.size).min(be) - bs) as usize;
                outs[i].extend_from_slice(&dec[from..to]);
            }
        }
        Ok(outs)
    }
}

fn parse_blocks_info(info: &[u8], version: u32) -> Result<(Vec<StorageBlock>, Vec<DirectoryNode>)> {
    let mut r = Reader::new(info, Endian::Big);
    let _hash = r.bytes(16)?;
    let block_entry = if version >= 9 { 18 } else { 10 };
    let n_blocks = r.count(block_entry)?;
    let mut blocks = Vec::with_capacity(n_blocks);
    for _ in 0..n_blocks {
        let uncompressed_size = r.u32()?;
        let compressed_size = r.u32()?;
        let flags = r.u16()?;
        if version >= 9 {
            // SPEC-GAP: §2.3 v9 per-block offset is read but blocks are still assumed contiguous.
            let _offset = r.u64()?;
        }
        blocks.push(StorageBlock {
            uncompressed_size,
            compressed_size,
            flags,
        });
    }
    let n_nodes = r.count(21)?;
    let mut nodes = Vec::with_capacity(n_nodes);
    for _ in 0..n_nodes {
        let offset = r.i64()?;
        let size = r.i64()?;
        if offset < 0 || size < 0 {
            return Err(Error::malformed("negative node offset/size"));
        }
        let flags = r.u32()?;
        let path = r.cstring()?;
        nodes.push(DirectoryNode {
            offset: offset as u64,
            size: size as u64,
            flags,
            path,
        });
    }
    Ok((blocks, nodes))
}

#[cfg(any(test, feature = "synthetic"))]
#[allow(dead_code)]
pub(crate) mod test_build {
    //! In-memory UnityFS builder used only by tests.
    use super::*;

    /// Compression choice for the synthetic bundle.
    #[derive(Clone, Copy)]
    pub enum Comp {
        None,
        Lz4,
        Lzma,
    }

    fn compress(c: Comp, d: &[u8]) -> (Vec<u8>, u16) {
        match c {
            Comp::None => (d.to_vec(), 0),
            Comp::Lz4 => (lz4_flex::block::compress(d), 2),
            Comp::Lzma => (crate::compression::lzma_raw_for_test(d), 1),
        }
    }

    /// Builds a v8 UnityFS bundle with the given nodes, split into `chunk`-byte blocks.
    pub fn build(
        nodes: &[(&str, u32, &[u8])],
        comp: Comp,
        chunk: usize,
        info_at_end: bool,
        pad_at_start: bool,
    ) -> Vec<u8> {
        let mut stream = Vec::new();
        let mut dir = Vec::new();
        for (path, flags, data) in nodes {
            dir.push((stream.len() as i64, data.len() as i64, *flags, *path));
            stream.extend_from_slice(data);
        }
        let mut blocks = Vec::new();
        let mut block_data = Vec::new();
        for c in stream.chunks(chunk.max(1)) {
            let (cd, f) = compress(comp, c);
            blocks.push((c.len() as u32, cd.len() as u32, f));
            block_data.extend_from_slice(&cd);
        }
        let mut info = vec![0u8; 16];
        info.extend_from_slice(&(blocks.len() as i32).to_be_bytes());
        for (u, c, f) in &blocks {
            info.extend_from_slice(&u.to_be_bytes());
            info.extend_from_slice(&c.to_be_bytes());
            info.extend_from_slice(&f.to_be_bytes());
        }
        info.extend_from_slice(&(dir.len() as i32).to_be_bytes());
        for (o, s, f, p) in &dir {
            info.extend_from_slice(&o.to_be_bytes());
            info.extend_from_slice(&s.to_be_bytes());
            info.extend_from_slice(&f.to_be_bytes());
            info.extend_from_slice(p.as_bytes());
            info.push(0);
        }
        let (cinfo, iflag) = compress(comp, &info);
        let mut flags = u32::from(iflag) | archive_flags::BLOCKS_AND_DIRECTORY_COMBINED;
        if info_at_end {
            flags |= archive_flags::BLOCKS_INFO_AT_END;
        }
        if pad_at_start {
            flags |= archive_flags::BLOCK_INFO_NEED_PADDING_AT_START;
        }
        let mut out = b"UnityFS\0".to_vec();
        out.extend_from_slice(&8u32.to_be_bytes());
        out.extend_from_slice(b"5.x.x\0");
        out.extend_from_slice(b"2022.3.22f1\0");
        out.extend_from_slice(&0i64.to_be_bytes());
        out.extend_from_slice(&(cinfo.len() as u32).to_be_bytes());
        out.extend_from_slice(&(info.len() as u32).to_be_bytes());
        out.extend_from_slice(&flags.to_be_bytes());
        while !out.len().is_multiple_of(16) {
            out.push(0);
        }
        if !info_at_end {
            out.extend_from_slice(&cinfo);
        }
        if pad_at_start {
            while !out.len().is_multiple_of(16) {
                out.push(0);
            }
        }
        out.extend_from_slice(&block_data);
        if info_at_end {
            out.extend_from_slice(&cinfo);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::test_build::{build, Comp};
    use super::*;

    fn payload(n: usize, seed: u8) -> Vec<u8> {
        (0..n)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed) % 7)
            .collect()
    }

    #[test]
    fn spec_8_header_vector() {
        // §8 synthetic header: ends at 0x32, 16-byte alignment moves to 0x40.
        let mut v = vec![0x55, 0x6E, 0x69, 0x74, 0x79, 0x46, 0x53, 0x00, 0, 0, 0, 8];
        v.extend_from_slice(b"5.x.x\0");
        v.extend_from_slice(b"2022.3.22f1\0");
        v.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x10, 0x00]);
        v.extend_from_slice(&[0, 0, 0, 0x5B, 0, 0, 0, 0x99, 0, 0, 0x02, 0x43]);
        assert_eq!(v.len(), 0x32);
        let mut r = Reader::new(&v, Endian::Big);
        assert_eq!(r.cstring().unwrap(), "UnityFS");
        assert_eq!(r.u32().unwrap(), 8);
        assert_eq!(r.cstring().unwrap(), "5.x.x");
        assert_eq!(r.cstring().unwrap(), "2022.3.22f1");
        assert_eq!(r.i64().unwrap(), 0x1000);
        assert_eq!(r.u32().unwrap(), 0x5B);
        assert_eq!(r.u32().unwrap(), 0x99);
        let flags = r.u32().unwrap();
        assert_eq!(flags, 0x243);
        assert_eq!(
            CompressionType::from_flags(flags).unwrap(),
            CompressionType::Lz4Hc
        );
        assert_ne!(flags & archive_flags::BLOCKS_AND_DIRECTORY_COMBINED, 0);
        assert_ne!(flags & archive_flags::BLOCK_INFO_NEED_PADDING_AT_START, 0);
        assert_eq!(r.position(), 0x32);
        let mut padded = v.clone();
        padded.resize(0x40, 0);
        let mut r2 = Reader::new(&padded, Endian::Big);
        r2.seek(0x32).unwrap();
        r2.align(16).unwrap();
        assert_eq!(r2.position(), 0x40);
        // The blob itself is a placeholder, so a full parse must fail cleanly, not panic.
        assert!(UnityFsBundle::parse(v, &LoadOptions::default()).is_err());
    }

    #[test]
    fn lz4_roundtrip_multi_block() {
        let a = payload(300_000, 1);
        let b = payload(1234, 9);
        let bytes = build(
            &[("CAB-a", 4, &a), ("CAB-a.resS", 0, &b)],
            Comp::Lz4,
            0x20000,
            false,
            false,
        );
        let bundle = UnityFsBundle::parse(bytes, &LoadOptions::default()).unwrap();
        assert_eq!(bundle.header().version, 8);
        assert_eq!(bundle.header().unity_revision, "2022.3.22f1");
        assert_eq!(bundle.blocks().len(), 3);
        assert_eq!(bundle.nodes().len(), 2);
        assert!(bundle.nodes()[0].is_serialized_file_flag());
        assert_eq!(bundle.read_node(&bundle.nodes()[0]).unwrap(), a);
        assert_eq!(bundle.read_node(&bundle.nodes()[1]).unwrap(), b);
        let all = bundle.read_all_nodes().unwrap();
        assert_eq!(all, vec![a, b]);
    }

    #[test]
    fn info_at_end_with_padding_and_lzma() {
        let a = payload(5000, 3);
        let bytes = build(&[("CAB-x", 4, &a)], Comp::Lzma, usize::MAX, true, true);
        let bundle = UnityFsBundle::parse(bytes, &LoadOptions::default()).unwrap();
        assert_eq!(bundle.read_node(&bundle.nodes()[0]).unwrap(), a);
    }

    #[test]
    fn uncompressed_with_padding() {
        let a = payload(77, 5);
        let bytes = build(&[("CAB-y", 4, &a)], Comp::None, 32, false, true);
        let bundle = UnityFsBundle::parse(bytes, &LoadOptions::default()).unwrap();
        assert_eq!(bundle.read_node(&bundle.nodes()[0]).unwrap(), a);
    }

    #[test]
    fn old_flag_rule_treats_0x200_as_encryption() {
        let a = payload(10, 5);
        let bytes = build(&[("CAB-y", 4, &a)], Comp::None, 32, false, true);
        let opts = LoadOptions {
            archive_flag_rule: ArchiveFlagRule::Old,
            ..LoadOptions::default()
        };
        assert!(matches!(
            UnityFsBundle::parse(bytes, &opts),
            Err(Error::Encrypted(_))
        ));
    }

    #[test]
    fn truncated_and_garbage_inputs_error() {
        let a = payload(1000, 2);
        let bytes = build(&[("CAB-z", 4, &a)], Comp::Lz4, 256, false, false);
        for cut in [0, 5, 20, 0x30, 0x45, bytes.len() - 1] {
            assert!(UnityFsBundle::parse(bytes[..cut].to_vec(), &LoadOptions::default()).is_err());
        }
        assert!(UnityFsBundle::parse(b"NotUnity\0".to_vec(), &LoadOptions::default()).is_err());
    }

    #[test]
    fn overlapping_nodes_rejected() {
        // Nodes partition the block stream; a directory whose nodes sum to more than the stream
        // would multiply memory use in `read_all_nodes`.
        let a = payload(100, 1);
        let b = payload(100, 2);
        let mut bytes = build(
            &[("CAB-a", 4, &a), ("CAB-b", 0, &b)],
            Comp::None,
            usize::MAX,
            false,
            false,
        );
        // info at 0x40: hash 16, count 4, one block 10, node count 4, node a (8 + 8 + 4 + 6).
        let node_b = 0x40 + 16 + 4 + 10 + 4 + 26;
        assert_eq!(&bytes[node_b..node_b + 8], &100i64.to_be_bytes());
        bytes[node_b..node_b + 8].copy_from_slice(&0i64.to_be_bytes());
        bytes[node_b + 8..node_b + 16].copy_from_slice(&200i64.to_be_bytes());
        assert!(matches!(
            UnityFsBundle::parse(bytes, &LoadOptions::default()),
            Err(Error::Malformed(_))
        ));
    }

    #[test]
    fn read_node_rejects_foreign_node() {
        let a = payload(100, 1);
        let bytes = build(&[("CAB-a", 4, &a)], Comp::None, usize::MAX, false, false);
        let bundle = UnityFsBundle::parse(bytes, &LoadOptions::default()).unwrap();
        let bogus = DirectoryNode {
            offset: u64::MAX - 1,
            size: 16,
            flags: 0,
            path: "x".into(),
        };
        assert!(bundle.read_node(&bogus).is_err());
    }

    #[test]
    fn decompressed_size_limit() {
        let a = payload(10_000, 2);
        let bytes = build(&[("CAB-z", 4, &a)], Comp::Lz4, 4096, false, false);
        let opts = LoadOptions {
            max_decompressed_size: 5000,
            ..LoadOptions::default()
        };
        assert!(matches!(
            UnityFsBundle::parse(bytes, &opts),
            Err(Error::LimitExceeded(_))
        ));
    }
}
