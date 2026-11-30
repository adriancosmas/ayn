"""Extract the Reicon icons ayn uses into crates/ayn-desktop/assets/icons.

Reicon (https://reicon.dev, MIT) ships icons as JS modules holding SVG markup.
This pulls the Outline weight of each icon below into a standalone SVG, plus
the Filled weight (as `<name>-filled.svg`) for icons listed in FILLED.

    npm pack reicon@1.2.5 && tar -xzf reicon-1.2.5.tgz
    python scripts/gen_icons.py package/icons
"""
import re
import sys
from pathlib import Path

# ayn name -> Reicon name
ICONS = {
    "notes": "Note2",
    "bookmark": "Bookmark",
    "code": "Code",
    "prompt": "MessageText",
    "trash": "Trash6",
    "refresh": "Refresh",
    "external": "ArrowUpRight",
    "file-plus": "FilePlus",
    "copy": "Copy",
    "check": "Check",
    "close": "Xmark",
    "plus": "Plus",
    "search": "SearchNormal",
    "arrow-left": "ArrowLeft",
    "sun": "Sun",
    "moon": "Moon",
    "sidebar-close": "SidebarLeft2",
    "sidebar-open": "SidebarLeft",
    "settings": "Setting2",
    "tag": "Tag",
}

# Icons that also need a Filled version (shown on the active sidebar row).
FILLED = ["notes", "bookmark", "code", "prompt", "settings"]

OUT = Path(__file__).resolve().parent.parent / "crates/ayn-desktop/assets/icons"


def weight(js: str, name: str, key: str) -> str:
    """`key` is "O" (Outline) or "F" (Filled)."""
    m = re.search(rf"\b{key}:\s*`(.*?)`", js, re.S)
    if not m:
        raise SystemExit(f"{name}: no {key} weight")
    return m.group(1)


def write(path: Path, body: str) -> None:
    path.write_text('<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" '
                    f'viewBox="0 0 24 24" fill="none">{body}</svg>\n', encoding="utf-8")


def main() -> None:
    src = Path(sys.argv[1])
    OUT.mkdir(parents=True, exist_ok=True)
    count = 0
    for ours, theirs in ICONS.items():
        js = (src / f"{theirs}.js").read_text(encoding="utf-8")
        write(OUT / f"{ours}.svg", weight(js, theirs, "O"))
        count += 1
        if ours in FILLED:
            write(OUT / f"{ours}-filled.svg", weight(js, theirs, "F"))
            count += 1
    print(f"wrote {count} icons to {OUT}")


if __name__ == "__main__":
    main()
