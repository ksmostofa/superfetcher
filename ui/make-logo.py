#!/usr/bin/env python3
"""One dog, three uses: page mascot, header logo and icon. Edit it here only."""
import pathlib
HEAD = 'M60 44C74 30 126 30 140 44L144 92C146 118 126 134 100 134 74 134 54 118 56 92Z'
LEFT = 'M60 44C42 30 20 46 17 76 15 98 26 110 37 102 49 93 51 76 58 66'
RIGHT = 'M140 44C158 30 180 46 183 76 185 98 174 110 163 102 151 93 149 76 142 66'
NOSE = 'M91 97H109C113 97 115 101 112 104L103 112C101 114 99 114 97 112L88 104C85 101 87 97 91 97Z'

def face(line, eye, paper, ink='currentColor', accent='var(--accent,#3f78ff)', more=''):
    return (f'<g fill="none" stroke="{ink}" stroke-width="{line}" stroke-linecap="round" stroke-linejoin="round">'
            f'<path d="{LEFT}" fill="{paper}"/><path d="{RIGHT}" fill="{accent}"/><path d="{HEAD}" fill="{paper}"/></g>'
            f'<g fill="{ink}"><g class="eyes"><circle cx="80" cy="80" r="{eye}"/><circle cx="120" cy="80" r="{eye}"/></g><path d="{NOSE}"{more}/></g>')

SVG = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="{}"{}>{}</svg>'
ui = pathlib.Path(__file__).parent
big = ' stroke="{}" stroke-width="7" stroke-linejoin="round"'
(ui / 'icon.svg').write_text(SVG.format('8 -6 184 184', '', '<g transform="translate(0 3)">' + face(13, 8.5, '#fff', '#15151a', '#3f78ff', big.format('#15151a')) + '</g>'))
logo = SVG.format('8 26 184 120', ' class="logo" aria-hidden="true"', face(14, 9, 'none', more=big.format('currentColor'))).replace(' xmlns="http://www.w3.org/2000/svg"', '')
paw = 'M{0} 140V128C{0} 112 {1} 112 {1} 128V140C{1} 150 {0} 150 {0} 140Z'
paws = ''.join(f'<path d="{paw.format(x, x + 30)}"/><path d="M{x + 10} 138v7M{x + 20} 138v7"/>' for x in (32, 138))
mascot = SVG.format('0 24 200 128', ' id="dog" role="img" aria-label="A dog waiting for a link" hidden',
                    face(5, 5, 'var(--panel)') + f'<g class="paws" fill="var(--panel)" stroke="currentColor" stroke-width="5" stroke-linecap="round" stroke-linejoin="round">{paws}</g>')
page = ui / 'index.html'
s = page.read_text()
for name, art in (('logo', logo), ('dog', mascot)):
    a, b = f'<!--{name}-->', f'<!--/{name}-->'
    s = s[:s.index(a) + len(a)] + art + s[s.index(b):]
page.write_text(s)
