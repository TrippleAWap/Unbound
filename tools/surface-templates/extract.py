"""Dev-only: extracts the per-pass body templates of crates/shaderlab/src/surface from Unity's
expansion of a reference surface shader (fixtures/unity-ref/shaders/*.generated.shader).

usage: python extract.py <fixture.generated.shader> <out dir> [suffix]

Each pass's first variant body (from '#include "UnityCG.cginc"' to the fragment shader's closing
brace) becomes <pass><suffix>.txt with the shader-specific parts replaced by the @...@
placeholders surface.rs fills in. Templates are per lighting model (one out dir each).

  standard: ref-surfacevertexcolor (base set; vertex color placeholders),
            ref-surfacenormalshadow: its shadow caster equals the plain one,
            ref-surfaceaddshadow (shadow_caster), ref-surfacenormal (suffix _normal)
  standard: ref-surfacealpha (suffix _alpha; its meta.txt equals the plain one)
  standard: ref-surfacecutout (suffix _cutout)
  lambert:  ref-surfacelambert
"""
import re
import sys

PASSES = {
    'forward rendering base pass': 'forward_base',
    'forward rendering additive lights pass': 'forward_add',
    'deferred shading pass': 'deferred',
    'shadow caster pass': 'shadow_caster',
    'meta information extraction pass': 'meta',
}


def bodies(lines):
    """(template name, first body line index, last) per pass, first variant only."""
    for i, l in enumerate(lines):
        m = re.fullmatch(r'\t// ---- (.*):', l)
        if not m or m.group(1) not in PASSES:
            continue
        first = next(j for j in range(i, len(lines)) if lines[j] == '#include "UnityCG.cginc"')
        end = next(j for j in range(first, len(lines))
                   if lines[j] == '#endif' and lines[j - 1] == '' and lines[j - 2] == '')
        last = end - 3
        assert lines[last] == '}', (m.group(1), lines[last])
        yield PASSES[m.group(1)], first, last


def uv_textures(text):
    m = re.search(r'// (\d+) texcoords actually used\n((?://   float2 \w+\n)*)', text)
    return re.findall(r'float2 (\w+)', m.group(2))


def template(name, text, uvs, all_uvs):
    text = re.sub(r'#line \d+ ""', '#line @LINE@ ""', text)
    a = text.index('/* UNITY: Original start of shader */') + len('/* UNITY: Original start of shader */')
    if '#include "UnityMetaPass.cginc"' in text:
        b = text.index('\n#include "UnityMetaPass.cginc"')
    else:
        b = text.index('\n\n// vertex-to-fragment')
    text = text[:a] + '@SNIPPET@' + text[b:]

    # Texcoord packing: two float2 per float4 pack, in Input order.
    packs = [uvs[i:i + 2] for i in range(0, len(uvs), 2)]
    # First pack register: 0, or 1 in a shadow caster (V2F_SHADOW_CASTER takes TEXCOORD0).
    m = re.search(r'pack0 : TEXCOORD(\d+);', text)
    base = int(m.group(1)) if m else 0
    decl = ''.join('  float%d pack%d : TEXCOORD%d; // %s\n' % (2 * len(p), i, base + i, ' '.join(p))
                   for i, p in enumerate(packs))
    xform = ''.join('  o.pack%d.%s = TRANSFORM_TEX(v.texcoord, %s);\n' % (i // 2, 'zw' if i % 2 else 'xy', t)
                    for i, t in enumerate(uvs))
    init = ''.join('  surfIN.uv%s.x = 1.0;\n' % t for t in all_uvs)
    assign = ''.join('  surfIN.uv%s = IN.pack%d.%s;\n' % (t, i // 2, 'zw' if i % 2 else 'xy')
                     for i, t in enumerate(uvs))
    st = ''.join('float4 %s_ST;\n' % t for t in uvs)
    if uvs:
        for old, new in [(decl, '@PACKS@' if base == 0 else '@PACKS%d@' % base), (xform, '@XFORM@'), (assign, '@SURFIN@'), (st, '@TEXST@')]:
            text = text.replace(old, new)
    # Every Input texcoord is initialised, used by this pass or not.
    if init:
        text = text.replace(init, '@UVINIT@')

    # Interpolator registers after the packs: TEXCOORDn -> @R(n - packs)@.
    n = len(packs)
    if not packs:  # a pass without texcoords keeps Unity's literal registers
        n = None
    reg = lambda r: '@R%d@' % (int(r) - n)
    if n is not None:
        text = re.sub(r'TEXCOORD(\d+)', lambda m: 'TEXCOORD' + reg(m.group(1)) if int(m.group(1)) >= n + base else m.group(0), text)
    text = text if n is None else re.sub(r'((?:UNITY_(?:LIGHTING|FOG|SHADOW)|DECLARE_LIGHT)_COORDS)\(([\d,]+)\)',
                  lambda m: m.group(1) + '(' + ','.join(reg(r) for r in m.group(2).split(',')) + ')', text)

    # Vertex color (`float4 color : COLOR` in Input).
    for line, ph in [('  fixed4 color : COLOR0;\n', '@COLORDECL@'), ('  o.color = v.color;\n', '@COLORVERT@'),
                     ('  surfIN.color.x = 1.0;\n', '@INPUTINIT@'), ('  surfIN.color = IN.color;\n', '@INPUTIN@')]:
        text = text.replace(line, ph)
    text = text.replace('  surf (surfIN, o);\n', '  @SURF@ (surfIN, o);\n')
    # alphatest:<property>
    text = text.replace('fixed _Cutoff;\n', 'fixed @CUTOFF@;\n').replace('clip (o.Alpha - _Cutoff);', 'clip (o.Alpha - @CUTOFF@);')
    if name == 'forward_base':
        text = text.replace('  c.rgb += o.Emission;\n', '')
        text, n = re.subn(r'(\n  c \+= Lighting\w* \(.*\);\n)', r'\1@EMISSION@', text)
        assert n == 1, 'no lighting call'
    for t in all_uvs:
        assert t not in text, ('unreplaced texcoord', t)
    assert re.search(r'pack\d', text) is None, 'unreplaced pack'
    return text


def main():
    src, out = sys.argv[1], sys.argv[2]
    suffix = sys.argv[3] if len(sys.argv) > 3 else ''
    lines = open(src, encoding='utf-8').read().replace('\r\n', '\n').split('\n')
    all_uvs = None
    for name, first, last in bodies(lines):
        text = '\n'.join(lines[first:last + 1]) + '\n'
        uvs = uv_textures('\n'.join(lines[first - 30:first]) + '\n')
        all_uvs = uvs if all_uvs is None else all_uvs  # the forward base pass reads them all
        path = '%s/%s%s.txt' % (out, name, suffix)
        open(path, 'w', encoding='utf-8', newline='\n').write(template(name, text, uvs, all_uvs))
        print(path)


main()
