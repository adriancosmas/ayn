"""Cut static Zalando Sans instances from the Google Fonts variable font.

GPUI embeds fonts from bytes; static files give each weight its own face,
which renders reliably on every platform backend.

    python scripts/gen_fonts.py <path to ZalandoSans[wdth,wght].ttf>

Source: https://github.com/google/fonts/tree/main/ofl/zalandosans (SIL OFL 1.1,
license copied to crates/ayn-desktop/assets/fonts/OFL.txt).
"""
import sys
from pathlib import Path

from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

FAMILY = "Zalando Sans"
WEIGHTS = {400: "Regular", 500: "Medium", 600: "SemiBold", 700: "Bold"}
OUT = Path(__file__).resolve().parent.parent / "crates/ayn-desktop/assets/fonts"


def set_names(font: TTFont, weight: int, style: str) -> None:
    name = font["name"]
    # 1/2: legacy family/subfamily (RIBBI); 16/17: typographic family/subfamily.
    legacy_family = FAMILY if style in ("Regular", "Bold") else f"{FAMILY} {style}"
    legacy_sub = style if style in ("Regular", "Bold") else "Regular"
    ps = f"ZalandoSans-{style}"
    for rec in list(name.names):
        if rec.nameID in (1, 2, 3, 4, 6, 16, 17, 25):
            name.removeNames(nameID=rec.nameID)
    for nid, value in {
        1: legacy_family,
        2: legacy_sub,
        3: f"{ps};static",
        4: f"{FAMILY} {style}",
        6: ps,
        16: FAMILY,
        17: style,
    }.items():
        name.setName(value, nid, 3, 1, 0x409)
        name.setName(value, nid, 1, 0, 0)
    font["OS/2"].usWeightClass = weight
    # fsSelection: bit 0 italic, bit 5 bold, bit 6 regular.
    sel = font["OS/2"].fsSelection & ~0b1100001
    sel |= 0b100000 if style == "Bold" else (0b1000000 if style == "Regular" else 0)
    font["OS/2"].fsSelection = sel
    font["head"].macStyle = 1 if style == "Bold" else 0


def main() -> None:
    src = Path(sys.argv[1])
    OUT.mkdir(parents=True, exist_ok=True)
    for weight, style in WEIGHTS.items():
        vf = TTFont(src)
        axes = {a.axisTag: a.defaultValue for a in vf["fvar"].axes}
        axes["wght"] = weight
        static = instantiateVariableFont(vf, axes)
        set_names(static, weight, style)
        path = OUT / f"ZalandoSans-{style}.ttf"
        static.save(path)
        print(f"wrote {path} ({path.stat().st_size // 1024} KB)")


if __name__ == "__main__":
    main()
