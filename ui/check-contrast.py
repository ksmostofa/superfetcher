#!/usr/bin/env python3
"""Fails if any theme has text that is hard to read (WCAG AA, 4.5:1)."""
import json, pathlib, sys
lin = lambda c: c / 12.92 if c <= .04045 else ((c + .055) / 1.055) ** 2.4
gam = lambda c: 12.92 * c if c <= .0031308 else 1.055 * c ** (1 / 2.4) - .055
rgb = lambda h: [lin(int(h[i:i + 2], 16) / 255) for i in (1, 3, 5)]
def lab(c):
    l, m, s = (sum(k * x for k, x in zip(r, c)) ** (1 / 3) for r in ((.4122214708, .5363325363, .0514459929), (.2119034982, .6806995451, .1073969566), (.0883024619, .2817188376, .6299787005)))
    return [.2104542553*l+.793617785*m-.0040720468*s, 1.9779984951*l-2.428592205*m+.4505937099*s, .0259040371*l+.7827717662*m-.808675766*s]
def back(c):
    l, m, s = ((c[0]+a*c[1]+b*c[2])**3 for a, b in ((.3963377774,.2158037573),(-.1055613458,-.0638541728),(-.0894841775,-1.291485548)))
    return [max(0, min(1, x)) for x in (4.0767416621*l-3.3077115913*m+.2309699292*s, -1.2684380046*l+2.6097574011*m-.3413193965*s, -.0041960863*l-.7034186147*m+1.707614701*s)]
mix = lambda a, p, b: back([p * x + (1 - p) * y for x, y in zip(lab(a), lab(b))])
lum = lambda c: .2126 * c[0] + .7152 * c[1] + .0722 * c[2]
def ratio(a, b):
    a, b = sorted((lum(a), lum(b)), reverse=True)
    return (a + .05) / (b + .05)
bad = 0
for key, t in json.loads((pathlib.Path(__file__).parent / 'themes.json').read_text()).items():
    for mode in ('light', 'dark'):
        ground, ink, accent, on = map(rgb, t[mode])
        dark = mode == 'dark'
        lift = mix(ink, .09, ground) if dark else [1, 1, 1]
        panel, raised = mix(ground, .4, lift), mix(ground, .08, lift)
        status = ('#57c785', '#e2b04a', '#ff8078') if dark else ('#1c7a3f', '#8a5a00', '#c02b2b')
        faint = mix(ink, .74 if dark else .84, ground)
        pairs = {'ink': (ink, raised), 'ink-2': (mix(ink, .9, ground), raised), 'accent text': (accent, panel), 'button': (on, accent)}
        pairs |= {f'faint on {n}': (faint, b) for n, b in (('chrome', ground), ('panel', panel), ('raised', raised))}
        pairs |= {f'{n} text': (rgb(c), panel) for n, c in zip(('good', 'warn', 'bad'), status)}
        for n, (a, b) in pairs.items():
            if ratio(a, b) < 4.5:
                bad += 1
                print(f'{key} {mode}: {n} {ratio(a, b):.2f}')
print('all themes readable' if not bad else f'{bad} problems')
sys.exit(bool(bad))
