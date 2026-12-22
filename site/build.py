#!/usr/bin/env python3
"""Builds the site into site/dist. Every number comes from the files in bench/."""
import html, json, pathlib, re, shutil, statistics as st
root = pathlib.Path(__file__).resolve().parent.parent
site, out = root / 'site', root / 'site/dist'
shutil.rmtree(out, ignore_errors=True)
out.mkdir()
page = (root / 'ui/index.html').read_text()
part = lambda n: re.search(f'<!--{n}-->(.*?)<!--/{n}-->', page, re.S)[1]
runs = json.loads((root / 'bench/controlled.json').read_text())['runs']
short = {'aria2 (16 connections)': 'aria2', 'hydra 1.2.0': 'Hydra', 'surge 0.13.1': 'Surge', 'superfetcher': 'Superfetcher'}
names = {'steady': 'Home line', 'lossy': 'Bad Wi-Fi', 'server': 'Slow server', 'every': 'Broken links', 'fast': 'Fast and far'}
race = []
for line in dict.fromkeys(r['line'] for r in runs):
    rows = []
    for tool in dict.fromkeys(r['tool'] for r in runs):
        mine = [r for r in runs if r['line'] == line and r['tool'] == tool]
        good = [r['seconds'] for r in mine if r['ok']]
        rows.append({'tool': short.get(tool, tool), 'seconds': st.median(good) if good else None, 'failed': len(mine) - len(good)})
    race.append({'name': names[line.split()[0].strip(':')], 'about': line, 'rows': rows})
real = json.loads((root / 'bench/results.json').read_text())['runs']
mb = lambda n: f'{n / 1e6:.1f} MB' if n < 1e7 else f'{n / 1e6:.0f} MB'
ups = ''
for f in dict.fromkeys(r['file'] for r in real if r['kind'] == 'update'):
    a, b = ([r['network_bytes'] for r in real if r['kind'] == 'update' and r['file'] == f and r['tool'].startswith(t)][0] for t in ('aria2', ('superf', 'fetchless')))
    name = html.escape(f.replace(', latest two', ''))
    ups += f'<li><span>{name}</span><i style="--w:100%"></i><b>{mb(a)}</b><i class="us" style="--w:{max(1, min(100, b / a * 100)):.1f}%"></i><b class="us">{mb(b)}</b></li>'
fill = {'logo': part('logo'), 'dog': part('dog').replace(' hidden', ''), 'leap': (site / 'leap.svg').read_text(), 'got-it': (site / 'got-it.svg').read_text(), 'race': json.dumps(race),
        'updates': ups, 'rounds': str(max(r['round'] for r in runs) + 1), 'verdict': (site / 'verdict.txt').read_text().strip()}
text = (site / 'template.html').read_text()
for k, v in fill.items():
    text = text.replace('{{' + k + '}}', v)
assert '{{' not in text, text[text.index('{{'):][:40]
(out / 'index.html').write_text(text)
for a, b in (('ui/icon.svg', 'icon.svg'), ('ui/inter.woff2', 'inter.woff2'), ('docs/app.png', 'app.png'), ('install.sh', 'install'), ('site/card.png', 'card.png')):
    if (root / a).exists():
        shutil.copy(root / a, out / b)
(out / '_headers').write_text("/install\n  Content-Type: text/plain; charset=utf-8\n/*\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: no-referrer\n")

# README: the same numbers as tables.
tools = [r['tool'] for r in race[0]['rows']]
tools = ['Superfetcher'] + [t for t in tools if t != 'Superfetcher']
rows = ['| Line | ' + ' | '.join(tools) + ' |', '|---|' + '---:|' * len(tools)]
for l in race:
    got = {r['tool']: r['seconds'] for r in l['rows']}
    best = min(v for v in got.values() if v)
    cell = lambda v: 'failed' if v is None else f'**{v:.1f}**' if v <= best * 1.01 else f'{v:.1f}'
    rows.append(f"| {l['name']}: {l['about']} | " + ' | '.join(cell(got[t]) for t in tools) + ' |')
up = ['| Update | aria2 | Superfetcher |', '|---|---:|---:|']
for f in dict.fromkeys(r['file'] for r in real if r['kind'] == 'update'):
    a, b = ([r['network_bytes'] for r in real if r['kind'] == 'update' and r['file'] == f and r['tool'].startswith(t)][0] for t in ('aria2', ('superf', 'fetchless')))
    up.append(f'| {f} | {mb(a)} | {mb(b)} |')
version = re.search(r'^version = "(.*)"', (root / 'Cargo.toml').read_text(), re.M)[1]
readme = (site / 'README.template.md').read_text()
for k, v in {'RACE': '\n'.join(rows), 'UPDATES': '\n'.join(up), 'ROUNDS': fill['rounds'], 'VERSION': version}.items():
    readme = readme.replace(f'@{k}@', v)
(root / 'README.md').write_text(readme)
print('built', sum(f.stat().st_size for f in out.iterdir()) // 1000, 'KB')
