"""Cuts Noto Sans SC, TC and KR to the characters Pley for Roku writes.

Roboto and the Roku's own font have no Chinese or Korean characters, so
the Roku app draws Chinese in Noto Sans SC and TC and Korean in Noto Sans
KR (OFL-1.1, google/fonts ofl/notosanssc, ofl/notosanstc and
ofl/notosanskr), cut to what it needs: each script's font gets its own
language's words (apps/roku/locales/zh-CN, zh-TW, ko), the characters the
code writes itself, the Chinese languages' names, and printable ASCII and
Latin-1, as static weights 400, 500 and 700 (Roboto's regular, medium and
bold). Only the KR font takes Hangul: the language list draws 한국어 in it
in every language. Noto Sans TC lacks the 简 of 简体中文, and Noto Sans KR
the 简, which the language list shows in their languages too: those fonts
take a character they lack from the SC font of their weight, the same
design.

Korean draws everything in Noto Sans KR, the server's words too: titles,
people, channels and profiles. Its cut also has the 2,350 Hangul syllables
and 51 Hangul letters of KS X 1001 (ks_x_1001_hangul: the EUC-KR set,
which holds what Korean text is written with); the Chinese fonts keep to
the app's own words, and a Chinese title outside them shows empty boxes.
That cut is about 0.45 MB a weight, and Roku takes a package of up to
4 MB: Korean has one weight, 500 (Medium), which the app draws regular,
medium and bold Korean in, and keeps only the features a shaper applies to
horizontal text, not the alternates (vertical, full-, half- and
proportional-width forms) that would add some 350 glyphs.

  pip install fonttools
  python scripts/subset-roku-cjk.py <dir with NotoSansSC[wght].ttf, NotoSansTC[wght].ttf and NotoSansKR[wght].ttf>

Run it again when the Chinese or Korean words change; the Roku app's tests
(apps/roku/scripts/font-check.mjs) say when a font lacks a character.
"""
import copy
import glob
import json
import os
import sys

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

root = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..')
app = os.path.join(root, 'apps', 'roku')
out = os.path.join(app, 'fonts')
fonts = sys.argv[1]
os.makedirs(out, exist_ok=True)


def strings(value):
    if isinstance(value, str):
        yield value
    elif isinstance(value, dict):
        for v in value.values():
            yield from strings(v)
    elif isinstance(value, list):
        for v in value:
            yield from strings(v)


def chars_of(language):
    text = set()
    for path in glob.glob(os.path.join(app, 'locales', language, '*.json')):
        with open(path, encoding='utf-8') as f:
            for s in strings(json.load(f)):
                text.update(s)
    return text


def hangul(c):
    """Whether c is Korean's: its letters (jamo) or its syllables."""
    at = ord(c)
    return 0x1100 <= at <= 0x11FF or 0x3130 <= at <= 0x318F or 0xA960 <= at <= 0xA97F or 0xAC00 <= at <= 0xD7FF


code = set()
for path in glob.glob(os.path.join(app, 'components', '**', '*.brs'), recursive=True):
    with open(path, encoding='utf-8') as f:
        code.update(c for c in f.read() if ord(c) > 0x2E7F)
base = {chr(c) for c in range(0x20, 0x7F)} | {chr(c) for c in range(0xA0, 0x100)}
base |= set('简体中文繁體中文') | set('，。、：；！？「」『』（）《》〈〉…—·％　')


def ks_x_1001_hangul():
    """KS X 1001's Hangul: its 51 letters (row 0xA4) and 2,350 syllables
    (rows 0xB0 to 0xC8), read through EUC-KR."""
    letters = {bytes([0xA4, c]).decode('euc_kr') for c in range(0xA1, 0xD4)}
    syllables = {bytes([r, c]).decode('euc_kr') for r in range(0xB0, 0xC9) for c in range(0xA1, 0xFF)}
    assert len(letters) == 51 and len(syllables) == 2350
    return letters | syllables


def borrow(font, donor, chars):
    """Gives font the glyphs of the characters it lacks that donor draws (a
    font of the same design, weight and units); returns those characters."""
    mine = font.getBestCmap()
    theirs = donor.getBestCmap()
    lacking = sorted(c for c in chars if ord(c) not in mine and ord(c) in theirs)
    order = list(font.getGlyphOrder())
    for c in lacking:
        source = theirs[ord(c)]
        glyph = donor['glyf'][source]
        name = f'uni{ord(c):04X}'
        if glyph.isComposite() or name in order:
            raise SystemExit(f'{c}: its glyph can\'t be copied')
        font['glyf'][name] = copy.deepcopy(glyph)
        font['hmtx'][name] = donor['hmtx'][source]
        font['vmtx'][name] = donor['vmtx'][source]
        for table in font['cmap'].tables:
            if table.format in (4, 12) and table.isUnicode():
                table.cmap[ord(c)] = name
        order.append(name)
    font.setGlyphOrder(order)
    return lacking


# The features HarfBuzz applies to horizontal text by default.
HORIZONTAL = ['ccmp', 'locl', 'mark', 'mkmk', 'rlig', 'calt', 'clig', 'liga', 'rclt', 'kern', 'curs', 'dist']

# SC first: TC and KR borrow from the SC font of their weight.
for script, language in [('SC', 'zh-CN'), ('TC', 'zh-TW'), ('KR', 'ko')]:
    chars = base | code | chars_of(language)
    weights = (400, 500, 700)
    if script == 'KR':
        chars |= ks_x_1001_hangul()
        weights = (500,)
    else:
        chars = {c for c in chars if not hangul(c)}
    source = os.path.join(fonts, f'NotoSans{script}[wght].ttf')
    for weight in weights:
        font = TTFont(source)
        # Named for its weight ("Noto Sans SC Bold", the bold bits set), not
        # all for the variable font's default (Thin): a renderer that finds
        # a face by its name, as brs-node does, would draw every weight
        # alike.
        static = instancer.instantiateVariableFont(font, {'wght': weight}, updateFontNames=True)
        options = subset.Options()
        options.layout_features = HORIZONTAL if script == 'KR' else ['*']
        options.name_IDs = ['*']
        options.notdef_outline = True
        subsetter = subset.Subsetter(options)
        subsetter.populate(text=''.join(sorted(chars)))
        subsetter.subset(static)
        borrowed = []
        if script != 'SC':
            borrowed = borrow(static, TTFont(os.path.join(out, f'noto-sc-{weight}.ttf')), chars)
        target = os.path.join(out, f'noto-{script.lower()}-{weight}.ttf')
        # The source's date, not today's: the same fonts each run.
        static.recalcTimestamp = False
        static.save(target)
        print(target, len(chars), 'characters', os.path.getsize(target) // 1024, 'KB', ''.join(borrowed))
