"""Cuts Noto Sans SC, TC and JP to the characters Pley for Roku writes.

Roboto and the Roku's own font have no Chinese or Japanese characters, so
the Roku app draws Chinese in Noto Sans SC and TC and Japanese in Noto Sans
JP (OFL-1.1, google/fonts ofl/notosanssc, ofl/notosanstc and
ofl/notosansjp), each in its own region's forms, cut to what it needs:
each font gets its own language's words (apps/roku/locales/zh-CN, zh-TW,
ja), the characters the code writes itself, the three languages' names,
and printable ASCII and Latin-1, as static weights 400, 500 and 700
(Roboto's regular, medium and bold). Noto Sans TC and JP lack the 简 of
简体中文, which the language list shows in every language: a font takes a
character it lacks from the SC font of its weight, the same design.

  pip install fonttools
  python scripts/subset-roku-cjk.py <dir with NotoSansSC[wght].ttf, NotoSansTC[wght].ttf and NotoSansJP[wght].ttf>

Run it again when the Chinese or Japanese words change; the Roku app's
tests (apps/roku/scripts/font-check.mjs) say when a font lacks a character.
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


code = set()
for path in glob.glob(os.path.join(app, 'components', '**', '*.brs'), recursive=True):
    with open(path, encoding='utf-8') as f:
        code.update(c for c in f.read() if ord(c) > 0x2E7F)
base = {chr(c) for c in range(0x20, 0x7F)} | {chr(c) for c in range(0xA0, 0x100)}
base |= set('简体中文繁體中文日本語') | set('，。、：；！？「」『』（）《》〈〉…—·％　・〜')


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


# SC first: TC and JP borrow from the SC font of its weight.
for script, language in [('SC', 'zh-CN'), ('TC', 'zh-TW'), ('JP', 'ja')]:
    chars = base | code | chars_of(language)
    source = os.path.join(fonts, f'NotoSans{script}[wght].ttf')
    for weight in (400, 500, 700):
        font = TTFont(source)
        # Named for its weight ("Noto Sans SC Bold", the bold bits set), not
        # all for the variable font's default (Thin): a renderer that finds
        # a face by its name, as brs-node does, would draw every weight
        # alike.
        static = instancer.instantiateVariableFont(font, {'wght': weight}, updateFontNames=True)
        options = subset.Options()
        options.layout_features = ['*']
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
