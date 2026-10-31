#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# dependencies = ["fonttools[woff]==4.60.2"]
# ///
"""Cut Geist and Geist Mono for the web from the committed source files.

A manual step, not part of the build. It writes `public/fonts/*.woff2` and
`src/styles/fonts.css`. From apps/web:

    uv run scripts/subset-fonts.py            # write the outputs
    pnpm build && uv run scripts/subset-fonts.py --check

Rerun it when CSS asks Geist or Geist Mono for a weight below 400 or for an
OpenType feature that is not in FEATURES, or when a source file changes.
`--check` finds both in the CSS and the components, fails when a built page or
script uses a character that a source has and a shipped file lacks, and fails
when a shipped file or fonts.css differs from what this script writes. New text
needs no rerun: each file keeps every character of its source, because the
dashboard shows page titles, paths and dates that cannot be listed.

Sources (`scripts/fonts/`, not served): the Fontsource 5.3.0 latin and
latin-ext files of Geist 1.800 and Geist Mono 1.701 that the site rendered with
before this script. Each one is cut one to one and keeps its unicode-range, so
each character renders from the same file as before: a file boundary stops
kerning and mark positioning. The ranges are wider than the files on purpose.
Chrome draws some characters of a range from a face that has no glyph for
them (U+2010 and U+2011 as its hyphen, letters such as Ǘ or ḅ as base letter
and mark, its .notdef where no font has a glyph), so a range cut to the cmap
changes how they render.

Each output keeps the source's hinting, glyph names and bounding boxes, has
only the OpenType features in FEATURES, and has the wght axis cut to 400-900.
"""

import argparse
import html
import io
import re
import sys
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

WEB = Path(__file__).resolve().parents[1]
SOURCES = WEB / "scripts" / "fonts"
OUT = WEB / "public" / "fonts"
CSS = WEB / "src" / "styles" / "fonts.css"
DIST = WEB / "dist"
# Where CSS and components set font weights and features.
STYLE_SOURCES = [WEB / "src"]

LATIN = (
    "U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,"
    "U+2000-206F,U+20AC,U+2122,U+2191,U+2193,U+2212,U+2215,U+FEFF,U+FFFD"
)
LATIN_EXT = (
    "U+0100-02BA,U+02BD-02C5,U+02C7-02CC,U+02CE-02D7,U+02DD-02FF,U+0304,U+0308,U+0329,"
    "U+1D00-1DBF,U+1E00-1E9F,U+1EF2-1EFF,U+2020,U+20A0-20AB,U+20AD-20C0,U+2113,U+2C60-2C7F,U+A720-A7FF"
)
# (CSS family, file, Fontsource unicode-range) in the order the faces are
# declared. Where two ranges overlap, the face declared last is tried first.
FILES = [
    ("Geist", "geist-latin.woff2", LATIN),
    ("Geist", "geist-latin-ext.woff2", LATIN_EXT),
    ("Geist Mono", "geist-mono-latin.woff2", LATIN),
    ("Geist Mono", "geist-mono-latin-ext.woff2", LATIN_EXT),
]

# The lightest weight the site sets is 400, the default master, so the cut
# drops the masters below it and keeps every other delta as it is. 900 stays:
# `bolder` in 600 or 650 text asks for 900.
WEIGHT = (400, 900)

# What browsers apply by default for Latin, plus tnum for `tabular-nums`. The
# sources also have dnom, frac, numr and pnum, which no CSS turns on. lnum,
# which the CSS turns on, is in neither family.
FEATURES = ["ccmp", "locl", "mark", "mkmk", "kern", "liga", "clig", "calt", "rlig", "rclt", "rvrn", "curs", "tnum"]  # fmt: skip
NUMERIC = {
    "tabular-nums": "tnum",
    "proportional-nums": "pnum",
    "oldstyle-nums": "onum",
    "lining-nums": "lnum",
    "slashed-zero": "zero",
    "ordinal": "ordn",
    "diagonal-fractions": "frac",
    "stacked-fractions": "afrc",
}

HEADER = (
    "/* Written by scripts/subset-fonts.py: do not edit, rerun it. Geist and Geist Mono\n"
    "   (SIL OFL 1.1, public/fonts/GEIST-OFL.txt), self-hosted as variable fonts so every\n"
    "   weight comes from one file per subset. */\n"
)


class Fail(Exception):
    pass


def parse_range(spec: str) -> set[int]:
    out: set[int] = set()
    for part in spec.split(","):
        lo, _, hi = part.removeprefix("U+").partition("-")
        out.update(range(int(lo, 16), int(hi or lo, 16) + 1))
    return out


def cmap(font: TTFont) -> set[int]:
    return set(font.getBestCmap())


def char_list(cps) -> str:
    return " ".join(f"U+{cp:04X} {chr(cp)}" for cp in sorted(cps))


# ---------------------------------------------------------------------- cut


def reload(font: TTFont) -> TTFont:
    buf = io.BytesIO()
    font.save(buf)
    buf.seek(0)
    return TTFont(buf, recalcTimestamp=False, recalcBBoxes=False)


def limit_weight(font: TTFont) -> TTFont:
    """Cut wght at the default master and keep the upper deltas as they are.

    The instancer rebuilds each glyph's deltas and rounds the points it infers,
    which moves pixels. A cut at the default leaves the upper deltas valid, so
    the glyph deltas come from the source and the instancer does the rest
    (fvar, STAT, HVAR, MVAR, GDEF), whose deltas are integers it keeps.
    """
    (axis,) = font["fvar"].axes
    if (axis.axisTag, axis.defaultValue, axis.maxValue) != ("wght", WEIGHT[0], WEIGHT[1]):
        raise Fail(f"want one wght axis with default {WEIGHT[0]} and maximum {WEIGHT[1]}")
    upper = {g: [v for v in vs if v.axes["wght"][1] > 0] for g, vs in font["gvar"].variations.items()}
    font = instancer.instantiateVariableFont(font, {"wght": WEIGHT})
    for g in font.getGlyphOrder():
        font["gvar"].variations[g] = upper.get(g, [])
    return font


def cut(source: Path, hinting: bool = True) -> bytes:
    # recalcTimestamp=False: the same input gives the same bytes.
    # recalcBBoxes=False: Chrome on macOS draws a glyph with other pixels when
    # the font's bounding box shrinks. Glyph names matter for the same reason.
    font = TTFont(source, recalcTimestamp=False, recalcBBoxes=False)
    options = subset.Options()
    options.layout_features = FEATURES
    options.hinting = hinting
    options.glyph_names = True
    options.notdef_outline = True
    options.name_IDs = ["*"]
    options.name_languages = ["*"]
    options.name_legacy = True
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=cmap(font))
    subsetter.subset(font)
    # Reload first: the instancer fails on a lazily loaded gvar entry of a
    # glyph the subsetter removed.
    font = limit_weight(reload(font))
    font.flavor = "woff2"
    buf = io.BytesIO()
    font.save(buf)
    return buf.getvalue()


def verify(name: str, source: Path, data: bytes) -> None:
    """Check the bytes that ship: font tools drop things."""
    font, src = TTFont(io.BytesIO(data)), TTFont(source)
    errors = []
    if cmap(font) != cmap(src):
        errors.append(f"cmap differs from the source: {char_list(cmap(font) ^ cmap(src))}")
    if font.getGlyphOrder()[0] != ".notdef" or not font["glyf"][".notdef"].numberOfContours:
        errors.append(".notdef outline lost")
    for tag in ("fpgm", "prep", "cvt ", "gasp"):
        if (tag in src) != (tag in font):
            errors.append(f"hinting table {tag!r} added or lost")
    if font["post"].formatType != src["post"].formatType:
        errors.append("glyph names lost")
    if [getattr(font["head"], k) for k in ("xMin", "yMin", "xMax", "yMax")] != [
        getattr(src["head"], k) for k in ("xMin", "yMin", "xMax", "yMax")
    ]:
        errors.append("head bounding box changed")
    for tag in ("GSUB", "GPOS"):
        if tag in font and font[tag].table.FeatureList:
            if extra := {r.FeatureTag for r in font[tag].table.FeatureList.FeatureRecord} - set(FEATURES):
                errors.append(f"{tag} features {sorted(extra)}")
    axes = [(a.axisTag, a.minValue, a.defaultValue, a.maxValue) for a in font["fvar"].axes]
    if axes != [("wght", WEIGHT[0], WEIGHT[0], WEIGHT[1])]:
        errors.append(f"axes {axes}")
    if font["OS/2"].usWeightClass != src["OS/2"].usWeightClass:
        errors.append("OS/2 weight class changed")
    if font["name"].getDebugName(1) != src["name"].getDebugName(1):
        errors.append("family name changed")
    if errors:
        raise Fail(f"{name}: " + "; ".join(errors))


def stylesheet() -> str:
    faces = [
        f'@font-face{{font-family:"{family}";src:url("/fonts/{name}") format("woff2");'
        f"font-weight:{WEIGHT[0]} {WEIGHT[1]};font-style:normal;font-display:swap;unicode-range:{ranges}}}\n"
        for family, name, ranges in FILES
    ]
    return HEADER + "".join(faces)


# -------------------------------------------------------------------- usage


def used_chars(dist: Path) -> set[int]:
    """Characters in the text of the built pages and in the dashboard's scripts."""
    pages = sorted(dist.rglob("*.html"))
    if not pages:
        raise Fail(f"no built pages under {dist}: run `pnpm build` first, or pass --dist")
    found: set[int] = set()
    for page in pages:
        text = page.read_text(encoding="utf-8")
        text = re.sub(r"<(script|style)\b[\s\S]*?</\1>", " ", text, flags=re.I)
        found.update(map(ord, html.unescape(re.sub(r"<[^>]*>", " ", text))))
    for script in sorted(dist.glob("_astro/*.js")):
        found.update(map(ord, script.read_text(encoding="utf-8")))
    return {cp for cp in found if cp > 0x20}


def style_problems() -> list[str]:
    """Weights below the cut and features the cut drops, in CSS and components."""
    problems = []
    dropped = set()
    for _, name, _ in FILES:
        font = TTFont(SOURCES / name)
        for tag in ("GSUB", "GPOS"):
            if tag in font and font[tag].table.FeatureList:
                dropped |= {r.FeatureTag for r in font[tag].table.FeatureList.FeatureRecord}
    dropped -= set(FEATURES)
    for folder in STYLE_SOURCES:
        for path in sorted(folder.rglob("*")):
            if path.suffix not in {".css", ".astro", ".tsx", ".ts", ".md", ".mdx"} or path == CSS:
                continue
            if "node_modules" in path.parts:
                continue
            text = path.read_text(encoding="utf-8")
            where = path.relative_to(WEB)
            for m in re.finditer(r"font-weight:\s*(\d+)|fontWeight:\s*[\"']?(\d+)|font-weight=\"(\d+)", text):
                if int(m[1] or m[2] or m[3]) < WEIGHT[0]:
                    problems.append(f"{where}: {m[0]} is below {WEIGHT[0]}")
            if re.search(r"font-weight:\s*lighter|fontWeight:\s*[\"']lighter", text):
                problems.append(f"{where}: a weight below {WEIGHT[0]}")
            for m in re.finditer(r"font-feature-settings:([^;}]*)|fontFeatureSettings:([^,}]*)", text):
                for tag in re.findall(r"[\"']([a-z0-9]{4})[\"']", m[1] or m[2]):
                    if tag in dropped:
                        problems.append(f"{where}: font-feature-settings {tag}")
            for m in re.finditer(r"font-variant(?:-numeric)?:([^;}]*)|fontVariantNumeric:([^,}]*)", text):
                for word in re.findall(r"[a-z-]+", m[1] or m[2]):
                    if NUMERIC.get(word) in dropped:
                        problems.append(f"{where}: font-variant {word} ({NUMERIC[word]})")
    return problems


# --------------------------------------------------------------------- main


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--check", action="store_true", help="verify the shipped outputs, write nothing")
    ap.add_argument("--dist", type=Path, default=DIST, help="built site (default: dist)")
    args = ap.parse_args()

    files = {}
    for _, name, _ in FILES:
        files[name] = cut(SOURCES / name)
        verify(name, SOURCES / name, files[name])
    css = stylesheet()

    if not args.check:
        for name, data in files.items():
            (OUT / name).write_bytes(data)
            print(f"[fonts] {name:<28} {len(data):>6} B  (source {(SOURCES / name).stat().st_size} B)")
        CSS.write_text(css, encoding="utf-8")
        print(f"[fonts] wrote {CSS.relative_to(WEB)}")
        return

    failed = style_problems()
    for name, data in files.items():
        shipped = OUT / name
        if not shipped.exists() or shipped.read_bytes() != data:
            failed.append(f"public/fonts/{name} differs from what the script writes")
    if not CSS.exists() or CSS.read_text(encoding="utf-8") != css:
        failed.append(f"{CSS.relative_to(WEB)} differs from what the script writes")
    used = used_chars(args.dist.resolve())
    for family in dict.fromkeys(f for f, _, _ in FILES):
        names = [name for f, name, _ in FILES if f == family]
        have = set().union(*(cmap(TTFont(SOURCES / name)) for name in names))
        ship = set().union(*(cmap(TTFont(OUT / name)) for name in names if (OUT / name).exists()))
        if missing := (used & have) - ship:
            failed.append(f"{family} lacks {char_list(missing)}, which the sources have")
    for message in failed:
        print(f"[fonts] FAIL {message}", file=sys.stderr)
    if failed:
        print("[fonts] rerun: uv run scripts/subset-fonts.py", file=sys.stderr)
        sys.exit(1)
    print(f"[fonts] --check: {len(files)} files match their sources and the site's CSS")


if __name__ == "__main__":
    try:
        main()
    except Fail as e:
        print(f"[fonts] FAIL {e}", file=sys.stderr)
        sys.exit(1)
