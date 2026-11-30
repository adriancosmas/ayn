"""Build crates/ayn-desktop/assets/theme.json from gpui-component's default
theme plus the tokens in DESIGN.md. Re-run after changing DESIGN.md colors:

    python scripts/gen_theme.py <path-to-gpui-component>/src/theme/default-theme.json
"""
import json
import sys
from pathlib import Path

NONE = "#00000000"  # no borders anywhere: surfaces separate by color instead.
BORDERS = ["border", "input.border", "sidebar.border", "window.border", "title_bar.border",
           "status_bar.border", "list.active.border", "table.row.border", "table.active.border"]

LIGHT = {
    "background": "#F5F5F5", "foreground": "#171717", "caret": "#171717",
    "ring": "#1F06AC", "selection.background": "#1F06AC33",
    "muted.background": "#EBEBEB", "muted.foreground": "#525252",
    "primary.background": "#1F06AC", "primary.hover.background": "#2D14C7",
    "primary.active.background": "#17048A", "primary.foreground": "#FFFFFF",
    "secondary.background": "#EBEBEB", "secondary.hover.background": "#E0E0E0",
    "secondary.active.background": "#D4D4D4", "secondary.foreground": "#171717",
    "accent.background": "#EBEBEB", "accent.foreground": "#171717",
    "link.foreground": "#1F06AC", "link.hover.foreground": "#2D14C7", "link.active.foreground": "#17048A",
    "list.background": "#FFFFFF", "list.hover.background": "#FAFAFA",
    "list.active.background": "#1F06AC14",
    "sidebar.background": "#FFFFFF", "sidebar.foreground": "#171717",
    "sidebar.accent.background": "#F0F0F0", "sidebar.accent.foreground": "#171717",
    "popover.background": "#FFFFFF", "popover.foreground": "#171717",
    "title_bar.background": "#F5F5F5", "status_bar.background": "#F5F5F5",
    "tab.active.background": "#FFFFFF", "tab.background": "#F5F5F5", "tab_bar.background": "#F5F5F5",
}
# Neutral greys (no hue). #1F06AC nearly disappears on #0A0A0A (1.6:1), so
# dark mode lifts the primary fill to #5B45F5 (white text 5.8:1, fill vs page
# 3.4:1) and uses the #9D8FFF tint for text-like uses (ring, links, selection).
DARK = {
    "background": "#0A0A0A", "foreground": "#FAFAFA", "caret": "#FAFAFA",
    "ring": "#9D8FFF", "selection.background": "#9D8FFF40",
    "muted.background": "#262626", "muted.foreground": "#A3A3A3",
    "primary.background": "#5B45F5", "primary.hover.background": "#6E5AF7",
    "primary.active.background": "#4A33E8", "primary.foreground": "#FFFFFF",
    "secondary.background": "#262626", "secondary.hover.background": "#2E2E2E",
    "secondary.active.background": "#363636", "secondary.foreground": "#FAFAFA",
    "accent.background": "#262626", "accent.foreground": "#FAFAFA",
    "link.foreground": "#9D8FFF", "link.hover.foreground": "#B3A8FF", "link.active.foreground": "#8A7AFF",
    "list.background": "#171717", "list.hover.background": "#1F1F1F",
    "list.active.background": "#5B45F54D",
    "sidebar.background": "#171717", "sidebar.foreground": "#FAFAFA",
    "sidebar.accent.background": "#222222", "sidebar.accent.foreground": "#FAFAFA",
    "popover.background": "#1F1F1F", "popover.foreground": "#FAFAFA",
    "title_bar.background": "#0A0A0A", "status_bar.background": "#0A0A0A",
    "tab.active.background": "#171717", "tab.background": "#0A0A0A", "tab_bar.background": "#0A0A0A",
}
for palette in (LIGHT, DARK):
    palette.update({k: NONE for k in BORDERS})

EDITOR = {
    "light": {"editor.background": "#FFFFFF", "editor.foreground": "#171717",
              "editor.active_line.background": "#F5F5F5"},
    "dark": {"editor.background": "#171717", "editor.foreground": "#FAFAFA",
             "editor.active_line.background": "#1F1F1F"},
}

# Code colours after Notion's text palette: grey comments, pink keywords, teal
# strings, orange numbers, blue functions, purple types, red tags.
def syntax(c):
    col = lambda v: {"color": v}
    return {
        "comment": col(c["gray"]), "comment.doc": col(c["gray"]),
        "keyword": col(c["pink"]), "title": col(c["pink"]),
        "string": col(c["green"]), "string.escape": col(c["green"]), "string.regex": col(c["green"]),
        "string.special": col(c["orange"]), "string.special.symbol": col(c["orange"]),
        "number": col(c["orange"]), "boolean": col(c["orange"]), "constant": col(c["orange"]),
        "attribute": col(c["orange"]), "variable.special": col(c["orange"]),
        "function": col(c["blue"]), "link_text": col(c["blue"]),
        "type": col(c["purple"]), "constructor": col(c["purple"]),
        "tag": col(c["red"]), "text.literal": col(c["green"]), "text.code.span": col(c["green"]),
    }

SYNTAX = {
    "light": syntax({"gray": "#9B9A97", "pink": "#AD1A72", "green": "#0F7B6C", "orange": "#D9730D",
                     "blue": "#0B6E99", "purple": "#6940A5", "red": "#E03E3E"}),
    "dark": syntax({"gray": "#979A9B", "pink": "#E255A1", "green": "#4DAB9A", "orange": "#FFA344",
                    "blue": "#529CCA", "purple": "#9A6DD7", "red": "#FF7369"}),
}

src = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
themes = []
for t in src["themes"]:
    mode = t["mode"]
    t = dict(t)
    t["name"] = "Ayn Light" if mode == "light" else "Ayn Dark"
    t["is_default"] = False
    t["radius"] = 8
    t["radius.lg"] = 12
    t["font.family"] = "Zalando Sans"
    t["shadow"] = False
    t["colors"] = {**t["colors"], **(LIGHT if mode == "light" else DARK)}
    hl = {**t.get("highlight", {}), **EDITOR[mode]}
    hl["syntax"] = {**hl.get("syntax", {}), **SYNTAX[mode]}
    t["highlight"] = hl
    themes.append(t)

out = Path(__file__).resolve().parent.parent / "crates/ayn-desktop/assets/theme.json"
out.write_text(json.dumps({"name": "Ayn", "author": "ayn", "themes": themes}, indent=2) + "\n",
               encoding="utf-8")
print(f"wrote {out}")
