//! Writers: TypeTree-driven object serialization, v22 SerializedFiles and UnityFS v8 bundles.
//!
//! Mirrors the readers in [`crate::value`], [`crate::serialized`] and [`crate::bundle`]; every
//! writer is tested by reading its output back. Only little-endian, type-tree-enabled v22
//! SerializedFiles are written (the Unity 2022.3 player layout).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;

use crate::bundle::{archive_flags, block_flags};
use crate::error::{Error, Result};
use crate::lzma::{self, Block, Step, DICTIONARY, PIECE};
use crate::serialized::{FileIdentifier, ScriptType, SerializedType};
use crate::typetree::{TypeTree, TypeTreeNode};
use crate::value::{Object, Value};

/// SerializedFile format generation written by [`SerializedFileWriter`].
pub const SERIALIZED_FORMAT: u32 = 22;

/// Unity's default bundle block size (128 KiB).
pub const DEFAULT_BLOCK_SIZE: usize = 0x20000;

fn bad(msg: impl Into<String>) -> Error {
    Error::malformed(msg.into())
}

// ---------------------------------------------------------------------------------------------
// Type trees

fn intern_string<'a>(
    strings: &mut Vec<u8>,
    offsets: &mut std::collections::HashMap<&'a str, u32>,
    s: &'a str,
) -> u32 {
    *offsets.entry(s).or_insert_with(|| {
        let off = strings.len() as u32;
        strings.extend_from_slice(s.as_bytes());
        strings.push(0);
        off
    })
}

/// Serializes `nodes` into the blob format (LE) with a local string buffer.
pub fn type_tree_blob(nodes: &[TypeTreeNode], format: u32) -> Vec<u8> {
    let mut strings: Vec<u8> = Vec::new();
    let mut offsets: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    let mut body = Vec::with_capacity(nodes.len() * 32);
    for n in nodes {
        let t = intern_string(&mut strings, &mut offsets, &n.type_name);
        let nm = intern_string(&mut strings, &mut offsets, &n.name);
        body.extend_from_slice(&(n.version as u16).to_le_bytes());
        body.push(n.level);
        body.push(n.type_flags as u8);
        body.extend_from_slice(&t.to_le_bytes());
        body.extend_from_slice(&nm.to_le_bytes());
        body.extend_from_slice(&n.byte_size.to_le_bytes());
        body.extend_from_slice(&n.index.to_le_bytes());
        body.extend_from_slice(&n.meta_flag.to_le_bytes());
        if format >= 19 {
            body.extend_from_slice(&n.ref_type_hash.to_le_bytes());
        }
    }
    let mut out = Vec::with_capacity(8 + body.len() + strings.len());
    out.extend_from_slice(&(nodes.len() as i32).to_le_bytes());
    out.extend_from_slice(&(strings.len() as i32).to_le_bytes());
    out.extend_from_slice(&body);
    out.extend_from_slice(&strings);
    out
}

// ---------------------------------------------------------------------------------------------
// Values

/// The zero value of the subtree rooted at `tree`'s root: zeros, empty strings and arrays.
pub fn default_value(tree: &TypeTree) -> Value {
    default_node(tree, 0)
}

/// [`default_value`] of the subtree rooted at node `i`.
pub fn default_value_at(tree: &TypeTree, i: usize) -> Value {
    default_node(tree, i)
}

fn default_node(tree: &TypeTree, i: usize) -> Value {
    let nodes = tree.nodes();
    let node = &nodes[i];
    let first_child = tree.children(i).next();
    match node.type_name.as_str() {
        "SInt8" | "short" | "SInt16" | "int" | "SInt32" | "long long" | "SInt64" => Value::Int(0),
        "UInt8" | "char" | "UInt16" | "unsigned short" | "UInt32" | "unsigned int" | "Type*"
        | "UInt64" | "unsigned long long" | "FileSize" => Value::UInt(0),
        "float" => Value::Float(0.0),
        "double" => Value::Double(0.0),
        "bool" => Value::Bool(false),
        "string" => Value::String(String::new()),
        "TypelessData" => Value::Bytes(Vec::new()),
        "map" => Value::Map(Vec::new()),
        "Array" => empty_array(tree, i),
        _ => match first_child {
            Some(c) if nodes[c].type_name == "Array" => empty_array(tree, c),
            Some(_) => Value::Object(Object {
                type_name: node.type_name.clone(),
                fields: tree
                    .children(i)
                    .map(|c| (nodes[c].name.clone(), default_node(tree, c)))
                    .collect(),
            }),
            None if node.byte_size > 0 => Value::Bytes(vec![0; node.byte_size as usize]),
            None => Value::Object(Object {
                type_name: node.type_name.clone(),
                fields: Vec::new(),
            }),
        },
    }
}

fn empty_array(tree: &TypeTree, array: usize) -> Value {
    let elem = tree.children(array).nth(1);
    match elem.map(|e| &tree.nodes()[e]) {
        Some(e) if matches!(e.type_name.as_str(), "UInt8" | "SInt8") => Value::Bytes(Vec::new()),
        _ => Value::Array(Vec::new()),
    }
}

/// Serializes `v` according to `tree` (little-endian). Alignment is relative to the start of
/// the returned buffer, which matches the file because objects are 8-aligned.
pub fn write_value(tree: &TypeTree, v: &Value) -> Result<Vec<u8>> {
    if tree.nodes().is_empty() {
        return Err(bad("empty type tree"));
    }
    let mut out = Vec::new();
    write_node(tree, 0, v, &mut out, None)?;
    Ok(out)
}

/// Where [`write_node`] is in the tree, for error messages: a chain of field names that is
/// only formatted when an error is reported (formatting it for every node took most of the
/// time of writing a large bundle).
struct At<'a> {
    parent: Option<&'a At<'a>>,
    name: &'a str,
}

impl std::fmt::Display for At<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(p) = self.parent {
            write!(f, "{p}.")?;
        }
        f.write_str(self.name)
    }
}

fn pad4(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn int_of(v: &Value, path: &At<'_>) -> Result<i64> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Int(i) => Ok(*i),
        Value::UInt(u) => Ok(*u as i64),
        _ => Err(bad(format!("{path}: expected integer, got {v:?}"))),
    }
}

fn float_of(v: &Value, path: &At<'_>) -> Result<f64> {
    match v {
        Value::Float(f) => Ok(f64::from(*f)),
        Value::Double(d) => Ok(*d),
        Value::Int(i) => Ok(*i as f64),
        Value::UInt(u) => Ok(*u as f64),
        _ => Err(bad(format!("{path}: expected float, got {v:?}"))),
    }
}

fn write_node(
    tree: &TypeTree,
    i: usize,
    v: &Value,
    out: &mut Vec<u8>,
    parent: Option<&At<'_>>,
) -> Result<()> {
    let nodes = tree.nodes();
    let node = &nodes[i];
    let at = At {
        parent,
        name: &node.name,
    };
    let path = &at;
    let mut align = node.aligns();
    let first_child = tree.children(i).next();
    match node.type_name.as_str() {
        "SInt8" | "UInt8" | "bool" => out.push(int_of(v, path)? as u8),
        "char" => {
            if node.byte_size == 2 {
                out.extend_from_slice(&(int_of(v, path)? as u16).to_le_bytes());
            } else {
                out.push(int_of(v, path)? as u8);
            }
        }
        "short" | "SInt16" | "UInt16" | "unsigned short" => {
            out.extend_from_slice(&(int_of(v, path)? as u16).to_le_bytes())
        }
        "int" | "SInt32" | "UInt32" | "unsigned int" | "Type*" => {
            out.extend_from_slice(&(int_of(v, path)? as u32).to_le_bytes())
        }
        "long long" | "SInt64" | "UInt64" | "unsigned long long" | "FileSize" => {
            out.extend_from_slice(&(int_of(v, path)? as u64).to_le_bytes())
        }
        "float" => out.extend_from_slice(&(float_of(v, path)? as f32).to_le_bytes()),
        "double" => out.extend_from_slice(&float_of(v, path)?.to_le_bytes()),
        "string" => {
            let s = v
                .as_str()
                .ok_or_else(|| bad(format!("{path}: expected string, got {v:?}")))?;
            out.extend_from_slice(&(s.len() as i32).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
            // Strings always align (their inner Array carries the flag).
            pad4(out);
        }
        "TypelessData" => {
            let b = v
                .as_bytes()
                .ok_or_else(|| bad(format!("{path}: expected bytes")))?;
            out.extend_from_slice(&(b.len() as i32).to_le_bytes());
            out.extend_from_slice(b);
        }
        "map" => {
            let array = first_child.ok_or_else(|| bad(format!("{path}: map without Array")))?;
            align |= nodes[array].aligns();
            let mut ac = tree.children(array);
            ac.next();
            let pair = ac
                .next()
                .ok_or_else(|| bad(format!("{path}: map without pair")))?;
            let mut pc = tree.children(pair);
            let (f, s) = match (pc.next(), pc.next()) {
                (Some(f), Some(s)) => (f, s),
                _ => return Err(bad(format!("{path}: map pair incomplete"))),
            };
            let Value::Map(m) = v else {
                return Err(bad(format!("{path}: expected map")));
            };
            out.extend_from_slice(&(m.len() as i32).to_le_bytes());
            for (k, val) in m {
                write_node(tree, f, k, out, Some(path))?;
                write_node(tree, s, val, out, Some(path))?;
            }
        }
        "Array" => write_array(tree, i, v, out, path)?,
        _ => match first_child {
            Some(c) if nodes[c].type_name == "Array" => {
                align |= nodes[c].aligns();
                write_array(tree, c, v, out, path)?;
            }
            Some(_) => {
                for c in tree.children(i) {
                    let fv = v
                        .get(&nodes[c].name)
                        .ok_or_else(|| bad(format!("{path}: missing field {}", nodes[c].name)))?;
                    write_node(tree, c, fv, out, Some(path))?;
                }
            }
            None => match v {
                Value::Bytes(b) if node.byte_size < 0 || b.len() == node.byte_size as usize => {
                    out.extend_from_slice(b)
                }
                Value::Object(o) if o.fields.is_empty() && node.byte_size <= 0 => {}
                _ => return Err(bad(format!("{path}: cannot write leaf {}", node.type_name))),
            },
        },
    }
    if align {
        pad4(out);
    }
    Ok(())
}

fn write_array(
    tree: &TypeTree,
    array: usize,
    v: &Value,
    out: &mut Vec<u8>,
    path: &At<'_>,
) -> Result<()> {
    let elem = tree
        .children(array)
        .nth(1)
        .ok_or_else(|| bad(format!("{path}: Array without data")))?;
    match v {
        Value::Bytes(b) => {
            out.extend_from_slice(&(b.len() as i32).to_le_bytes());
            out.extend_from_slice(b);
        }
        Value::Array(a) => {
            out.extend_from_slice(&(a.len() as i32).to_le_bytes());
            for e in a {
                write_node(tree, elem, e, out, Some(path))?;
            }
        }
        _ => return Err(bad(format!("{path}: expected array, got {v:?}"))),
    }
    Ok(())
}

impl Value {
    /// Mutable field lookup for objects.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut Value> {
        match self {
            Value::Object(o) => o.fields.iter_mut().find(|(n, _)| n == name).map(|(_, v)| v),
            _ => None,
        }
    }

    /// Replaces the value at a `.`-separated field path. Errors if any segment is missing, so
    /// typos in field names can't silently write nothing.
    pub fn set(&mut self, path: &str, v: Value) -> Result<()> {
        let mut cur = self;
        for seg in path.split('.') {
            cur = cur
                .get_mut(seg)
                .ok_or_else(|| bad(format!("no field {seg:?} in path {path:?}")))?;
        }
        *cur = v;
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// SerializedFile

/// One object to write: its path ID, index into the writer's `types`, and serialized bytes.
#[derive(Debug, Clone)]
pub struct WriteObject {
    /// Path ID, unique within the file.
    pub path_id: i64,
    /// Index into [`SerializedFileWriter::types`].
    pub type_index: usize,
    /// Serialized object bytes (see [`write_value`]).
    pub data: Vec<u8>,
}

/// Builds a little-endian, type-tree-enabled v22 SerializedFile.
#[derive(Debug, Clone)]
pub struct SerializedFileWriter {
    /// Engine version string, e.g. `"2022.3.22f1"`.
    pub unity_version: String,
    /// BuildTarget (19 = StandaloneWindows64).
    pub target_platform: i32,
    /// Types; each must carry a type tree.
    pub types: Vec<SerializedType>,
    /// Objects in file order.
    pub objects: Vec<WriteObject>,
    /// Script types (MonoScript references).
    pub script_types: Vec<ScriptType>,
    /// External files; PPtr `m_FileID` N refers to `externals[N-1]`.
    pub externals: Vec<FileIdentifier>,
    /// Ref types (SerializeReference).
    pub ref_types: Vec<SerializedType>,
    /// User information string.
    pub user_information: String,
}

/// BuildTarget for 64-bit Windows standalone players.
pub const TARGET_STANDALONE_WINDOWS64: i32 = 19;

impl SerializedFileWriter {
    /// An empty writer for `unity_version` on `target_platform`.
    pub fn new(unity_version: &str, target_platform: i32) -> Self {
        Self {
            unity_version: unity_version.into(),
            target_platform,
            types: Vec::new(),
            objects: Vec::new(),
            script_types: Vec::new(),
            externals: Vec::new(),
            ref_types: Vec::new(),
            user_information: String::new(),
        }
    }

    fn write_type(m: &mut Vec<u8>, t: &SerializedType, is_ref: bool) -> Result<()> {
        m.extend_from_slice(&t.class_id.to_le_bytes());
        m.push(u8::from(t.is_stripped));
        m.extend_from_slice(&t.script_type_index.to_le_bytes());
        if (is_ref && t.script_type_index >= 0) || t.class_id == 114 {
            m.extend_from_slice(&t.script_id.unwrap_or([0; 16]));
        }
        m.extend_from_slice(&t.old_type_hash.unwrap_or([0; 16]));
        let tree = t
            .type_tree
            .as_ref()
            .ok_or_else(|| bad(format!("type {} has no type tree", t.class_id)))?;
        m.extend_from_slice(&type_tree_blob(tree.nodes(), SERIALIZED_FORMAT));
        if is_ref {
            for s in [&t.class_name, &t.namespace, &t.assembly_name] {
                m.extend_from_slice(s.as_bytes());
                m.push(0);
            }
        } else {
            m.extend_from_slice(&(t.type_dependencies.len() as i32).to_le_bytes());
            for d in &t.type_dependencies {
                m.extend_from_slice(&d.to_le_bytes());
            }
        }
        Ok(())
    }

    /// Serializes the file.
    pub fn build(&self) -> Result<Vec<u8>> {
        const HEADER: usize = 0x30;
        let mut m = Vec::new();
        m.extend_from_slice(self.unity_version.as_bytes());
        m.push(0);
        m.extend_from_slice(&self.target_platform.to_le_bytes());
        m.push(1); // enableTypeTree
        m.extend_from_slice(&(self.types.len() as i32).to_le_bytes());
        for t in &self.types {
            Self::write_type(&mut m, t, false)?;
        }

        // Unity looks objects up by binary search, so the table must be sorted by path ID
        // (real 2022.3 files are). Data is laid out in the same order.
        let mut objects: Vec<&WriteObject> = self.objects.iter().collect();
        objects.sort_by_key(|o| o.path_id);
        if let Some(w) = objects.windows(2).find(|w| w[0].path_id == w[1].path_id) {
            return Err(bad(format!("duplicate path ID {}", w[0].path_id)));
        }

        // Object data offsets (relative to the data area), each object 8-aligned.
        let mut offsets = Vec::with_capacity(objects.len());
        let mut off = 0u64;
        for o in &objects {
            if o.type_index >= self.types.len() {
                return Err(bad(format!(
                    "object {} has type index out of range",
                    o.path_id
                )));
            }
            offsets.push(off);
            off = (off + o.data.len() as u64 + 7) & !7;
        }
        m.extend_from_slice(&(self.objects.len() as i32).to_le_bytes());
        for (o, start) in objects.iter().zip(&offsets) {
            while !(HEADER + m.len()).is_multiple_of(4) {
                m.push(0);
            }
            m.extend_from_slice(&o.path_id.to_le_bytes());
            m.extend_from_slice(&(*start as i64).to_le_bytes());
            m.extend_from_slice(&(o.data.len() as u32).to_le_bytes());
            m.extend_from_slice(&(o.type_index as i32).to_le_bytes());
        }

        m.extend_from_slice(&(self.script_types.len() as i32).to_le_bytes());
        for s in &self.script_types {
            m.extend_from_slice(&s.local_serialized_file_index.to_le_bytes());
            while !(HEADER + m.len()).is_multiple_of(4) {
                m.push(0);
            }
            m.extend_from_slice(&s.local_identifier_in_file.to_le_bytes());
        }

        m.extend_from_slice(&(self.externals.len() as i32).to_le_bytes());
        for e in &self.externals {
            m.extend_from_slice(e.temp_empty.as_bytes());
            m.push(0);
            m.extend_from_slice(&e.guid);
            m.extend_from_slice(&e.kind.to_le_bytes());
            m.extend_from_slice(e.path.as_bytes());
            m.push(0);
        }

        m.extend_from_slice(&(self.ref_types.len() as i32).to_le_bytes());
        for t in &self.ref_types {
            Self::write_type(&mut m, t, true)?;
        }
        m.extend_from_slice(self.user_information.as_bytes());
        m.push(0);

        let data_offset = ((HEADER + m.len()) as u64 + 15) & !15;
        let mut out = Vec::with_capacity(data_offset as usize + off as usize);
        out.extend_from_slice(&[0; 8]); // legacy metadataSize, fileSize
        out.extend_from_slice(&SERIALIZED_FORMAT.to_be_bytes());
        out.extend_from_slice(&[0; 4]); // legacy dataOffset
        out.extend_from_slice(&[0, 0, 0, 0]); // little-endian + reserved
        out.extend_from_slice(&(m.len() as u32).to_be_bytes());
        let size_at = out.len();
        out.extend_from_slice(&0u64.to_be_bytes());
        out.extend_from_slice(&data_offset.to_be_bytes());
        out.extend_from_slice(&0u64.to_be_bytes());
        debug_assert_eq!(out.len(), HEADER);
        out.extend_from_slice(&m);
        for (o, start) in objects.iter().zip(&offsets) {
            out.resize((data_offset + start) as usize, 0);
            out.extend_from_slice(&o.data);
        }
        let len = out.len() as u64;
        out[size_at..size_at + 8].copy_from_slice(&len.to_be_bytes());
        Ok(out)
    }
}

// ---------------------------------------------------------------------------------------------
// UnityFS

/// How much is looked up at a time for LZMA, which takes memory of four times the size. What can
/// still be repeated from before is looked up again, so this is well over the dictionary's size.
const LZMA_STRETCH: usize = 32 << 20;

/// Block compression for [`BundleWriter`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Compression {
    /// Stored.
    None,
    /// LZ4 block format, flagged as LZ4HC like Unity's default chunked bundles.
    #[default]
    Lz4,
    /// Raw LZMA1 in a single block, like `BuildAssetBundleOptions.None`.
    Lzma,
}

/// One file inside a bundle.
#[derive(Debug, Clone)]
pub struct BundleNode {
    /// Path, e.g. `"CAB-<hash>"`.
    pub path: String,
    /// Node flags (4 = SerializedFile).
    pub flags: u32,
    /// Contents.
    pub data: Vec<u8>,
}

/// Builds a UnityFS v8 archive with the blocks info at the front, combined with the directory.
#[derive(Debug, Clone)]
pub struct BundleWriter {
    /// Engine revision, e.g. `"2022.3.22f1"`.
    pub unity_revision: String,
    /// Block compression.
    pub compression: Compression,
    /// Threads compressing blocks.
    pub workers: usize,
    /// Runs first on each of them (to lower its priority).
    pub on_worker: fn(),
    /// Files.
    pub nodes: Vec<BundleNode>,
}

fn block_len(data: &[u8]) -> Result<u32> {
    let too_many = |_| bad(format!("{} bytes are too many for one block", data.len()));
    u32::try_from(data.len()).map_err(too_many)
}

impl BundleWriter {
    /// An empty LZ4 bundle writer.
    pub fn new(unity_revision: &str) -> Self {
        Self {
            unity_revision: unity_revision.into(),
            compression: Compression::Lz4,
            workers: 1,
            on_worker: || {},
            nodes: Vec::new(),
        }
    }

    /// `work` done on each item, in the items' order.
    fn on_workers<T: Sync, R: Send>(&self, items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
        let next = AtomicUsize::new(0);
        let run = || {
            (self.on_worker)();
            let mut done = Vec::new();
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else {
                    return done;
                };
                done.push((i, work(item)));
            }
        };
        let mut all: Vec<_> = std::thread::scope(|s| {
            let n = self.workers.clamp(1, items.len().max(1));
            let threads: Vec<_> = (0..n).map(|_| s.spawn(run)).collect();
            threads
                .into_iter()
                .flat_map(|t| t.join().expect("a compression thread panicked"))
                .collect()
        });
        all.sort_by_key(|(i, _)| *i);
        all.into_iter().map(|(_, r)| r).collect()
    }

    /// The blocks compressed, and the flags that say how.
    fn compress(&self, blocks: &[&[u8]]) -> (Vec<Vec<u8>>, u16) {
        match self.compression {
            Compression::None => (blocks.iter().map(|b| b.to_vec()).collect(), 0),
            Compression::Lz4 => (self.on_workers(blocks, |b| lz4_flex::block::compress(b)), 3),
            Compression::Lzma => {
                let streams = blocks.iter().map(|b| self.lzma(b)).collect();
                (streams, 1 | block_flags::STREAMED)
            }
        }
    }

    /// `data` as one stream, written while what the next stretch repeats is looked up.
    fn lzma(&self, data: &[u8]) -> Vec<u8> {
        let on_worker = self.on_worker;
        std::thread::scope(|s| {
            let (found, steps) = sync_channel::<Vec<Vec<Step>>>(1);
            let stream = s.spawn(move || {
                on_worker();
                lzma::stream(data, steps.into_iter().flatten().flatten())
            });
            for start in (0..data.len()).step_by(LZMA_STRETCH) {
                let from = start.saturating_sub(DICTIONARY);
                let end = data.len().min(start + LZMA_STRETCH);
                let block = Block::new(&data[from..end]);
                let pieces: Vec<usize> = (start..end).step_by(PIECE).collect();
                let steps = self.on_workers(&pieces, |piece| block.steps(piece - from));
                found.send(steps).expect("a compression thread panicked");
            }
            drop(found);
            stream.join().expect("a compression thread panicked")
        })
    }

    /// Serializes the archive.
    pub fn build(&self) -> Result<Vec<u8>> {
        let mut stream = Vec::new();
        let mut dir = Vec::new();
        for n in &self.nodes {
            dir.push((
                stream.len() as i64,
                n.data.len() as i64,
                n.flags,
                n.path.as_str(),
            ));
            stream.extend_from_slice(&n.data);
        }
        let chunks: Vec<&[u8]> = match self.compression {
            // One of everything, or VRChat refuses the upload. The test for it says more.
            Compression::Lzma => vec![&stream],
            _ => stream.chunks(DEFAULT_BLOCK_SIZE).collect(),
        };
        let (packed, compression) = self.compress(&chunks);
        let mut blocks = Vec::new();
        let mut block_data = Vec::new();
        for (c, cd) in chunks.iter().zip(packed) {
            blocks.push((block_len(c)?, block_len(&cd)?, compression));
            block_data.extend_from_slice(&cd);
        }
        let mut info = vec![0u8; 16]; // uncompressedDataHash (unused by readers)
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
        // Unity compresses the blocks info with LZ4HC regardless of block compression.
        let cinfo = lz4_flex::block::compress(&info);
        let mut flags = 3 | archive_flags::BLOCKS_AND_DIRECTORY_COMBINED;
        // It only aligns blocks that can be read on their own.
        let is_aligned = self.compression != Compression::Lzma;
        if is_aligned {
            flags |= archive_flags::BLOCK_INFO_NEED_PADDING_AT_START;
        }

        let mut out = b"UnityFS\0".to_vec();
        out.extend_from_slice(&8u32.to_be_bytes());
        out.extend_from_slice(b"5.x.x\0");
        out.extend_from_slice(self.unity_revision.as_bytes());
        out.push(0);
        let size_at = out.len();
        out.extend_from_slice(&0i64.to_be_bytes());
        out.extend_from_slice(&(cinfo.len() as u32).to_be_bytes());
        out.extend_from_slice(&(info.len() as u32).to_be_bytes());
        out.extend_from_slice(&flags.to_be_bytes());
        while !out.len().is_multiple_of(16) {
            out.push(0);
        }
        out.extend_from_slice(&cinfo);
        while is_aligned && !out.len().is_multiple_of(16) {
            out.push(0);
        }
        out.extend_from_slice(&block_data);
        let len = out.len() as i64;
        out[size_at..size_at + 8].copy_from_slice(&len.to_be_bytes());
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bundle::UnityFsBundle;
    use crate::reader::{Endian, Reader};
    use crate::serialized::SerializedFile;
    use crate::typetree::test_build::nodes;
    use crate::typetree::ALIGN_BYTES;
    use crate::value::{read_object, ReadLimits};
    use crate::LoadOptions;

    fn tree() -> TypeTree {
        TypeTree::from_nodes(nodes(&[
            (0, "Thing", "Base", -1, 0),
            (1, "string", "m_Name", -1, 0),
            (2, "Array", "Array", -1, ALIGN_BYTES),
            (3, "int", "size", 4, 0),
            (3, "char", "data", 1, 0),
            (1, "UInt8", "m_Enabled", 1, ALIGN_BYTES),
            (1, "Vector3f", "m_Pos", 12, 0),
            (2, "float", "x", 4, 0),
            (2, "float", "y", 4, 0),
            (2, "float", "z", 4, 0),
            (1, "vector", "m_Bytes", -1, 0),
            (2, "Array", "Array", -1, ALIGN_BYTES),
            (3, "int", "size", 4, 0),
            (3, "UInt8", "data", 1, 0),
            (1, "PPtr<Object>", "m_Ref", 12, 0),
            (2, "int", "m_FileID", 4, 0),
            (2, "SInt64", "m_PathID", 8, 0),
        ]))
        .unwrap()
    }

    #[test]
    fn default_then_set_roundtrips() {
        let t = tree();
        let mut v = default_value(&t);
        v.set("m_Name", Value::String("Cube".into())).unwrap();
        v.set("m_Enabled", Value::UInt(1)).unwrap();
        v.set("m_Pos.y", Value::Float(1.5)).unwrap();
        v.set("m_Bytes", Value::Bytes(vec![7, 8, 9])).unwrap();
        v.set("m_Ref.m_PathID", Value::Int(-3)).unwrap();
        assert!(v.set("m_Pos.w", Value::Float(0.0)).is_err());
        let bytes = write_value(&t, &v).unwrap();
        let mut r = Reader::new(&bytes, Endian::Little);
        let back = read_object(&t, &mut r, &ReadLimits::default()).unwrap();
        assert_eq!(r.position(), bytes.len());
        assert_eq!(back.path("m_Name").unwrap().as_str(), Some("Cube"));
        assert_eq!(back.path("m_Pos.y").unwrap().as_f32(), Some(1.5));
        assert_eq!(
            back.path("m_Bytes").unwrap().as_bytes(),
            Some(&[7u8, 8, 9][..])
        );
        assert_eq!(back.path("m_Ref.m_PathID").unwrap().as_i64(), Some(-3));
    }

    #[test]
    fn write_value_reports_missing_field_path() {
        let t = tree();
        let v = Value::Object(Object {
            type_name: "Thing".into(),
            fields: vec![("m_Name".into(), Value::String(String::new()))],
        });
        let e = write_value(&t, &v).unwrap_err().to_string();
        assert!(e.contains("m_Enabled"), "{e}");
    }

    #[test]
    fn write_value_reports_the_full_path_of_a_bad_leaf() {
        let t = tree();
        let mut v = default_value(&t);
        v.set("m_Pos.y", Value::String("up".into())).unwrap();
        let e = write_value(&t, &v).unwrap_err().to_string();
        assert!(e.contains("Base.m_Pos.y: expected float"), "{e}");
    }

    fn sample_file() -> Vec<u8> {
        let t = tree();
        let mut w = SerializedFileWriter::new("2022.3.22f1", TARGET_STANDALONE_WINDOWS64);
        w.types.push(SerializedType {
            class_id: 114,
            is_stripped: false,
            script_type_index: 0,
            script_id: Some([0xAB; 16]),
            old_type_hash: Some([0xCD; 16]),
            type_tree: Some(t.clone()),
            class_name: String::new(),
            namespace: String::new(),
            assembly_name: String::new(),
            type_dependencies: vec![],
        });
        let mut v = default_value(&t);
        v.set("m_Name", Value::String("abc".into())).unwrap();
        for (pid, name) in [(1i64, "a"), (-7, "bcdefgh")] {
            v.set("m_Name", Value::String(name.into())).unwrap();
            w.objects.push(WriteObject {
                path_id: pid,
                type_index: 0,
                data: write_value(&t, &v).unwrap(),
            });
        }
        w.script_types.push(ScriptType {
            local_serialized_file_index: 0,
            local_identifier_in_file: 1,
        });
        w.externals.push(FileIdentifier {
            temp_empty: String::new(),
            guid: [0x11; 16],
            kind: 0,
            path: "Library/unity default resources".into(),
        });
        w.user_information = "info".into();
        w.build().unwrap()
    }

    #[test]
    fn serialized_file_roundtrips() {
        let bytes = sample_file();
        let f = SerializedFile::parse(bytes).unwrap();
        assert_eq!(f.header.version, 22);
        assert_eq!(f.unity_version, "2022.3.22f1");
        assert_eq!(f.target_platform, 19);
        assert_eq!(f.types[0].script_id, Some([0xAB; 16]));
        assert_eq!(f.types[0].old_type_hash, Some([0xCD; 16]));
        assert_eq!(f.objects.len(), 2);
        assert!(f.objects.iter().all(|o| o.byte_start % 8 == 0));
        // Added as 1, -7: written sorted by path ID.
        let ids: Vec<i64> = f.objects.iter().map(|o| o.path_id).collect();
        assert_eq!(ids, [-7, 1]);
        assert_eq!(f.script_types[0].local_identifier_in_file, 1);
        assert_eq!(f.externals[0].path, "Library/unity default resources");
        assert_eq!(f.externals[0].guid, [0x11; 16]);
        assert_eq!(f.user_information, "info");
        let o = f.object(-7).unwrap();
        let v = f.read_value(o, &ReadLimits::default()).unwrap();
        assert_eq!(v.path("m_Name").unwrap().as_str(), Some("bcdefgh"));
    }

    #[test]
    fn bundle_roundtrips_all_compressions() {
        let file = sample_file();
        let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        for c in [Compression::None, Compression::Lz4, Compression::Lzma] {
            let mut w = BundleWriter::new("2022.3.22f1");
            w.compression = c;
            w.nodes.push(BundleNode {
                path: "CAB-test".into(),
                flags: 4,
                data: file.clone(),
            });
            w.nodes.push(BundleNode {
                path: "CAB-test.resS".into(),
                flags: 0,
                data: big.clone(),
            });
            let bytes = w.build().unwrap();
            let len = bytes.len();
            let b = UnityFsBundle::parse(bytes, &LoadOptions::default()).unwrap();
            assert_eq!(b.header().size, len as i64);
            assert_eq!(b.header().unity_revision, "2022.3.22f1");
            let nodes = b.read_all_nodes().unwrap();
            assert_eq!(nodes[0], file, "{c:?}");
            assert_eq!(nodes[1], big, "{c:?}");
        }
    }

    /// Keeps an LZMA bundle in one block, because VRChat refuses it otherwise.
    ///
    /// Up to 0.0.5 the data was cut into blocks of 32 MiB, to compress several at the same time.
    /// We read such a file without trouble, but VRChat checks every upload, and answers "File
    /// forbidden" when the avatar is loaded. In December 2026 the same avatar of 38 MiB was
    /// refused as two blocks and accepted as one. It was only that large with Optimize on, which
    /// made Optimize look like the cause.
    ///
    /// Unity makes one block whatever the size, with the flags below: all 710 of its LZMA bundles
    /// that we looked at are like that. So don't cut the data again to save time. The test needs
    /// more than 32 MiB, since smaller avatars never were cut and always uploaded fine.
    #[test]
    fn lzma_is_one_block_however_large_as_unity_writes_it() {
        let random: Vec<u8> = (0..1u32 << 15)
            .flat_map(|i| {
                i.wrapping_mul(0x9E37_79B1)
                    .rotate_left(i % 31)
                    .to_le_bytes()
            })
            .collect();
        let mut data = random.repeat(33 << 3);
        for (i, page) in data.chunks_mut(1 << 16).enumerate() {
            page[..8].copy_from_slice(&i.to_le_bytes());
        }
        let mut w = BundleWriter::new("2022.3.22f1");
        w.compression = Compression::Lzma;
        w.workers = 4;
        w.nodes.push(BundleNode {
            path: "CAB-test".into(),
            flags: 4,
            data: data.clone(),
        });
        let b = UnityFsBundle::parse(w.build().unwrap(), &LoadOptions::default()).unwrap();
        let blocks: Vec<_> = b
            .blocks()
            .map(|b| (b.uncompressed_size as usize, b.flags))
            .collect();
        assert_eq!(blocks, [(data.len(), 0x41)]);
        assert_eq!(b.header().flags, 0x43);
        assert!(b.read_all_nodes().unwrap()[0] == data);
    }

    #[test]
    fn lzma_compresses_the_same_on_any_number_of_threads() {
        let mut w = BundleWriter::new("2022.3.22f1");
        w.compression = Compression::Lzma;
        let data: Vec<u8> = (0..3 * PIECE as u32 + 1)
            .map(|i| (i.wrapping_mul(i) % 241) as u8)
            .collect();
        w.nodes.push(BundleNode {
            path: "CAB-test".into(),
            flags: 0,
            data: data.clone(),
        });
        let one = w.build().unwrap();
        w.workers = 3;
        assert!(w.build().unwrap() == one);
        let b = UnityFsBundle::parse(one, &LoadOptions::default()).unwrap();
        assert!(b.read_all_nodes().unwrap()[0] == data);
    }
}
