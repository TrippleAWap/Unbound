//! Dev tool: re-emit a Unity-built bundle through our writers to bisect load failures.
//!
//! `cargo run -p unity-format --example rewrap -- <in> <out> <mode>`
//! - `wrap-lz4` / `wrap-lzma` / `wrap-none`: same SerializedFile bytes, our UnityFS container.
//! - `reser`: re-serialize the SerializedFile with `SerializedFileWriter` (object bytes kept),
//!   then wrap with LZ4. Tests our SerializedFile metadata writer.

use unity_assets::bundle::UnityFsBundle;
use unity_assets::serialized::SerializedFile;
use unity_assets::write::{
    BundleNode, BundleWriter, Compression, SerializedFileWriter, WriteObject,
};
use unity_assets::LoadOptions;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, mode] = a.as_slice() else {
        panic!("usage: rewrap <in> <out> wrap-lz4|wrap-lzma|wrap-none|reser");
    };
    let b = UnityFsBundle::parse(std::fs::read(input).expect("read"), &LoadOptions::default())
        .expect("parse bundle");
    let revision = b.header().unity_revision.clone();
    let mut nodes = Vec::new();
    for n in b.nodes() {
        let mut data = b.read_node(n).expect("node");
        if mode == "reser" && n.is_serialized_file_flag() {
            let f = SerializedFile::parse(data).expect("serialized");
            let mut w = SerializedFileWriter::new(&f.unity_version, f.target_platform);
            w.types = f.types.clone();
            w.script_types = f.script_types.clone();
            w.externals = f.externals.clone();
            w.ref_types = f.ref_types.clone();
            w.user_information = f.user_information.clone();
            w.objects = f
                .objects
                .iter()
                .map(|o| WriteObject {
                    path_id: o.path_id,
                    type_index: o.type_index.expect("type index"),
                    data: f.object_bytes(o).to_vec(),
                })
                .collect();
            data = w.build().expect("build sf");
        }
        nodes.push(BundleNode {
            path: n.path.clone(),
            flags: n.flags,
            data,
        });
    }
    let mut w = BundleWriter::new(&revision);
    w.compression = match mode.as_str() {
        "wrap-lzma" => Compression::Lzma,
        "wrap-none" => Compression::None,
        _ => Compression::Lz4,
    };
    w.nodes = nodes;
    std::fs::write(output, w.build().expect("build bundle")).expect("write");
    println!("wrote {output}");
}
