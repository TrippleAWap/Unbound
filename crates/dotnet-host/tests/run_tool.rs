//! Runs a tool of our own in the worker, which has to be built first:
//! `dotnet publish dotnet/Worker -c Release -o target/release/tools-host`.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use dotnet_host::{Assets, Changed, Host};

const PREFAB: &str = "00000000000000000000000000000001";
const SHADER: &str = "00000000000000000000000000000007";

const AVATAR: &[(&str, &str, &str)] = &[
    (PREFAB, "Assets/Bot.prefab", include_str!("avatar.prefab")),
    (
        "00000000000000000000000000000002",
        "Assets/Plain.mat",
        include_str!("plain.mat"),
    ),
    (
        SHADER,
        "Assets/Old/Paint.shader",
        "Shader \"Test/OldPaint\" { }",
    ),
];

struct Avatar;

impl Assets for Avatar {
    fn list(&self) -> Vec<(&str, &str)> {
        AVATAR.iter().map(|&(guid, path, _)| (guid, path)).collect()
    }

    fn content(&self, guid: &str) -> Cow<'_, [u8]> {
        let found = AVATAR.iter().find(|(g, ..)| *g == guid);
        found.map_or(&[][..], |(_, _, text)| text.as_bytes()).into()
    }

    fn meta(&self, _: &str) -> Cow<'_, [u8]> {
        Cow::Borrowed(&[])
    }

    fn texture_size(&self, _: &str) -> (u32, u32) {
        (0, 0)
    }
}

fn text<'a>(changed: &'a [Changed], path: &str) -> &'a str {
    let found = changed.iter().find(|c| c.path == path);
    let found = found.unwrap_or_else(|| panic!("{path} is not among the changed files"));
    std::str::from_utf8(&found.data).expect("text")
}

#[test]
#[ignore = "needs .NET and the built worker"]
fn a_tool_changes_the_avatar() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let named = std::env::var_os("UNBOUND_TOOLS_HOST").map(PathBuf::from);
    let host = Host {
        worker: named
            .unwrap_or_else(|| here.join("../../target/release/tools-host/unbound-tools.dll")),
        tools: vec![here.join("tests/tool")],
        cache: here.join("../../target/tools-test-cache"),
    };
    let outcome = host.run(PREFAB, &Avatar).expect("runs");

    let prefab = text(&outcome.changed, "Assets/Bot.prefab");
    assert!(prefab.contains("m_Name: Added"), "{prefab}");
    assert!(!prefab.contains("guid: 00000000000000000000000000000002"));
    let painted = text(&outcome.changed, "Assets/Painted/Bot.mat");
    assert!(
        painted.contains("_Color: {r: 0, g: 1, b: 0, a: 1}"),
        "{painted}"
    );

    // The avatar's own copy of the tool's shader is an older one.
    let shader = text(&outcome.changed, "Assets/tool/Shaders/Paint.shader");
    assert!(shader.contains("Test/Paint"));
    text(&outcome.changed, "Assets/tool/Shaders/Paint.hlsl");
    assert!(!outcome.changed.iter().any(|c| c.path.ends_with(".cs")));

    let [failure] = &outcome.failures[..] else {
        panic!("{:?}", outcome.failures);
    };
    assert!(
        failure.contains("ToolForMoreThanTheShimHas") && failure.contains("Lightmapping"),
        "{failure}"
    );
}
