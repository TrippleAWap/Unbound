"""Writes THIRD-PARTY.txt for a release: every crate the two programs are built from, with its
licence texts, and the parts that don't come from crates.

    python tools/release/third_party.py <out file>
"""

import json
import re
import subprocess
import sys
from pathlib import Path

TARGET = "x86_64-pc-windows-msvc"
PROGRAMS = {"editor", "mcp-server"}
LICENCE_FILE = re.compile(r"^(LICEN[CS]E|COPYING|NOTICE|UNLICENSE)", re.IGNORECASE)
RULE = "=" * 80
THIN_RULE = "-" * 80

OTHER_PARTS = """\
In tools-host: Roslyn (Microsoft.CodeAnalysis, MIT, (c) .NET Foundation and Contributors), Newtonsoft.Json (MIT, (c) James Newton-King).
vkd3d-shader.dll: vkd3d 1.19 (LGPL-2.1 or later), unmodified, built as a separate DLL that you may replace; see the vkd3d-*.txt files. Source: https://dl.winehq.org/vkd3d/source/vkd3d-1.19.tar.xz"""


def metadata():
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    return json.loads(out)


def shipped_crates(meta):
    """The crates that end up in the programs (proc macros included), without our own."""
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    ours = set(meta["workspace_members"])
    packages = {p["id"]: p for p in meta["packages"]}
    todo = [id for id in ours if packages[id]["name"] in PROGRAMS]
    seen = set(todo)
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            if all(k["kind"] in ("dev", "build") for k in dep["dep_kinds"]) or dep["pkg"] in seen:
                continue
            seen.add(dep["pkg"])
            todo.append(dep["pkg"])
    return [packages[id] for id in seen - ours]


def version_key(version):
    return [int(p) if p.isdigit() else 0 for p in re.split(r"[.+-]", version)]


def licence_texts(package):
    folder = Path(package["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and LICENCE_FILE.match(f.name))
    return [f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip() for f in files]


def main(out):
    crates = shipped_crates(metadata())
    crates.sort(key=lambda p: version_key(p["version"]), reverse=True)
    crates.sort(key=lambda p: p["name"])

    lines = ["Libraries in Unbound and their licences.", ""]
    by_text = {}
    for p in crates:
        name = f"{p['name']} {p['version']}"
        lines.append(f"{name}: {p.get('license') or 'see below'} {p.get('repository') or ''}".rstrip())
        for text in licence_texts(p):
            by_text.setdefault(text, []).append(name)
    lines += ["", OTHER_PARTS, ""]
    for text, names in by_text.items():
        lines += [RULE, ", ".join(names), THIN_RULE, text, ""]

    Path(out).write_text("\n".join(lines), encoding="utf-8", newline="\r\n")
    print(f"wrote {out}: {len(crates)} crates, {len(by_text)} licence texts")


if __name__ == "__main__":
    main(*sys.argv[1:])
