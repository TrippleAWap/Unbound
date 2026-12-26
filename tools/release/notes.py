"""Prints a version's section of CHANGELOG.md as the release's text on GitHub, each list item on
one line (the editor shows it before updating):

    python tools/release/notes.py 0.0.5 > notes.md
"""

import sys
from pathlib import Path

CHANGELOG = Path(__file__).resolve().parents[2] / "CHANGELOG.md"


def section(version):
    heading = f"## {version}"
    lines = CHANGELOG.read_text(encoding="utf-8").splitlines()
    if heading not in lines:
        sys.exit(f"CHANGELOG.md has no '{heading}' section")
    start = lines.index(heading) + 1
    end = next((i for i in range(start, len(lines)) if lines[i].startswith("## ")), len(lines))
    return lines[start:end]


def unwrapped(lines):
    out = []
    for line in lines:
        if line.startswith("  ") and line.strip() and out:
            out[-1] += " " + line.strip()
        else:
            out.append(line)
    return "\n".join(out).strip()


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    print(unwrapped(section(sys.argv[1])))
