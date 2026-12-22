#!/usr/bin/env -S uv run --with potracer --with pillow --with numpy --with scipy
"""Turns the ink drawings into the small vectors the app uses. Run it after changing a drawing."""
import pathlib
import numpy as np
from PIL import Image
from potrace import Bitmap
from scipy import ndimage as nd

here = pathlib.Path(__file__).parent
ui = here.parent / 'ui'


def trace(mask, scale, dx=0, dy=0, tidy=60):
    d = ''
    f = lambda p: f'{(p.x - dx) * scale:.1f} {(p.y - dy) * scale:.1f}'
    for c in Bitmap(~mask).trace(turdsize=tidy, alphamax=1.15, opttolerance=.5):
        d += 'M' + f(c.start_point)
        for s in c.segments:
            d += f'L{f(s.c)}L{f(s.end_point)}' if s.is_corner else f'C{f(s.c1)} {f(s.c2)} {f(s.end_point)}'
        d += 'Z'
    return d


def load(path, box=None, zoom=1):
    i = Image.open(path).convert('L')
    i = i.crop(box) if box else i
    return np.asarray(i.resize((i.width * zoom, i.height * zoom), Image.LANCZOS)) > 128


def swap(page, name, svg):
    a, b = f'<!--{name}-->', f'<!--/{name}-->'
    s = page.read_text()
    page.write_text(s[:s.index(a) + len(a)] + svg + s[s.index(b):])


# Logo: a white sticker shape, ink on it, and the frisbee in colour.
white = load(here / 'logo.png')
parts, _ = nd.label(white)
rim = np.argmax(np.bincount(parts.ravel())[1:]) + 1
shape = nd.binary_fill_holes(white)
ys, xs = np.where(shape)
x0, y0, x1, y1 = xs.min(), ys.min(), xs.max() + 1, ys.max() + 1
size = max(x1 - x0, y1 - y0)
k = 100 / size
ox, oy = x0 - (size - (x1 - x0)) / 2, y0 - (size - (y1 - y0)) / 2
lab, n = nd.label(white)
disc = np.zeros_like(white)
for i, (cy, cx) in enumerate(nd.center_of_mass(white, lab, range(1, n + 1)), 1):
    # the white areas in the lower left are the frisbee
    u, v, area = (cx - x0) / (x1 - x0), (cy - y0) / (y1 - y0), (lab == i).sum()
    print(f'white area {i}: centre {u:.2f},{v:.2f} size {area}')
    if v > .7 and u < .55 and area < .2 * shape.sum() and area > 400:
        disc |= lab == i
art = (f'<path fill="#fff" d="{trace(shape, k, ox, oy)}"/>'
       f'<path fill="#0b0b0d" d="{trace(shape & ~white, k, ox, oy)}"/>'
       '<path style="fill:{}" d="' + trace(nd.binary_dilation(disc, iterations=2), k, ox, oy) + '"/>')
(ui / 'icon.svg').write_text(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">{art.format("#e8313f")}</svg>')
swap(ui / 'index.html', 'logo', f'<svg class="logo" viewBox="0 0 100 100" aria-hidden="true">{art.format("var(--disc)")}</svg>')

# Peeking dog: the front view down to just under the nose; the box hides the rest.
z = 6
light = load(here / 'turnaround.png', (62, 232, 236, 340), z)
ink = nd.binary_opening(~light, iterations=2)
ink[int(ink.shape[0] * .78):, int(ink.shape[1] * .8):] = False  # the tip of the tail
closed = ink.copy()
closed[-3:, :] |= np.convolve(ink[-12:].any(0), np.ones(3), 'same') > 0
cols = np.where(ink[-6:].any(0))[0]
closed[-4:, cols.min():cols.max() + 1] = True
body = nd.binary_fill_holes(closed)
lab, n = nd.label(body)
body = lab == np.argmax(np.bincount(lab.ravel())[1:]) + 1
h, w = body.shape
s = 200 / w
H = h * s
halo = nd.binary_dilation(np.pad(body, 40), iterations=14)
pad = 40
paw = lambda x: (f'<path d="M{x} {H + 13}c-3-9 0-21 14-21s17 12 14 21c-2 7-8 8-14 8s-12-1-14-8Z"/><path d="M{x + 9} {H + 11}v7M{x + 19} {H + 11}v7"/>')
peek = (f'<svg id="dog" viewBox="-14 -14 228 {H + 38:.0f}" role="img" aria-label="A dog waiting for a link" hidden>'
        f'<path class="halo" d="{trace(halo, s, pad, pad)}"/><path fill="#fff" d="{trace(body, s)}"/><path fill="#0b0b0d" d="{trace(ink & body, s, tidy=30)}"/>'
        f'<g fill="#fff" stroke="#0b0b0d" stroke-width="5" stroke-linecap="round" stroke-linejoin="round">{paw(34)}{paw(138)}</g></svg>')
swap(ui / 'index.html', 'dog', peek)
print('icon', len((ui / 'icon.svg').read_text()), 'bytes; dog', len(peek))

# The leap, for the site: the dog and the frisbee are separate, so it can fly.
rgb = np.asarray(Image.open(here / 'catch.png').convert('RGB')).astype(int)
red = (rgb[..., 0] - rgb[..., 1] > 70)
ink = rgb.max(2) < 120
lab, n = nd.label(nd.binary_dilation(ink | red, iterations=2))
mark = np.bincount(lab[red], minlength=n + 1).argmax()
near = lab == mark
k = 1000 / rgb.shape[1]
body = nd.binary_fill_holes(nd.binary_dilation(ink & ~near, iterations=2))
body = nd.binary_erosion(body, iterations=2)
body = nd.binary_opening(body, iterations=6)
disc = nd.binary_fill_holes(near & (ink | red))
leap = (f'<svg class="leap" viewBox="60 100 880 360" role="img" aria-label="A spotted dog leaping after a red frisbee">'
        f'<path class="paper" d="{trace(body, k)}"/><path fill="currentColor" d="{trace(ink & ~near, k, tidy=25)}"/>'
        f'<g class="disc"><path fill="#0b0b0d" d="{trace(disc, k)}"/><path fill="#e8313f" d="{trace(near & red & ~ink, k, tidy=25)}"/></g></svg>')
(here.parent / 'site/leap.svg').write_text(leap)
print('leap', len(leap), 'bytes')


def scene(name, label, gaps=()):
    """A whole drawing as three flat layers: paper, red, ink. Cropped to its contents."""
    rgb = np.asarray(Image.open(here / f'{name}.png').convert('RGB')).astype(int)
    red = nd.binary_opening(rgb[..., 0] - rgb[..., 1] > 70, iterations=1)
    ink = rgb.max(2) < 125
    ys, xs = np.where(nd.binary_opening(ink | red, iterations=1))
    x, y, w, h = xs.min() - 8, ys.min() - 8, np.ptp(xs) + 16, np.ptp(ys) + 16
    k = 600 / w
    solid = nd.binary_fill_holes(nd.binary_dilation(ink | red, iterations=2))
    solid = nd.binary_opening(nd.binary_erosion(solid, iterations=2), iterations=7)
    # Gaps one can see through, by a point inside each (fractions of the drawing).
    white, _ = nd.label(~nd.binary_dilation(ink | red, iterations=1))
    for u, v in gaps:
        solid &= ~nd.binary_dilation(white == white[int(y + v * h), int(x + u * w)], iterations=3)
    lab, n = nd.label(solid)
    solid = lab == np.argmax(np.bincount(lab.ravel())[1:]) + 1
    svg = (f'<svg class="scene" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 {h * k:.0f}" role="img" aria-label="{label}">'
           f'<path fill="#fff" d="{trace(solid, k, x, y)}"/><path fill="#e8313f" d="{trace(nd.binary_dilation(red, iterations=2) & solid, k, x, y)}"/>'
           f'<path class="ink" fill="#0b0b0d" d="{trace(ink, k, x, y, tidy=30)}"/></svg>')
    (here.parent / f'site/{name}.svg').write_text(svg)
    print(name, len(svg), 'bytes')


scene('got-it', 'The dog lying down with a paw on its frisbee, unimpressed')
scene('deliver', 'The dog bringing back the frisbee', [(.79, .72), (.61, .78)])
