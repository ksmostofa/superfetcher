#!/usr/bin/env python3
"""Builds the site into site/dist. Every number comes from the files in bench/."""
import contextlib, html, io, json, pathlib, re, shutil, statistics as st, sys
root = pathlib.Path(__file__).resolve().parent.parent
site, out = root / 'site', root / 'site/dist'
shutil.rmtree(out, ignore_errors=True)
out.mkdir()
page = (root / 'ui/index.html').read_text()
part = lambda n: re.search(f'<!--{n}-->(.*?)<!--/{n}-->', page, re.S)[1]
sys.path.insert(0, str(root / 'bench'))
import score as sums
runs, troubles, situations, score, order = sums.read([root / 'bench/v1.json'])
total = {t: st.mean(v) for t, v in score.items() if None not in v}
order = sorted(total, key=lambda t: -total[t])
rounds = max(r['round'] for r in runs) + 1
# The site shows the lines people know. The README has all of them.
tabs = {'Phone, 4G': 'Phone', 'Busy cafe Wi-Fi': 'Café Wi-Fi', 'Cable': 'Cable', 'Another continent': 'Far away', 'Satellite, low orbit': 'Satellite', 'Host with 1 MB/s per connection': 'Slow host'}
where = {r['line']: r for r in runs}
assert set(tabs) <= set(where), 'a line was renamed'
race = [{'name': 'Overall', 'score': True, 'about': 'Out of 100: the average of speed, reliability, data and manners.', 'rows': [{'tool': t, 'value': total[t]} for t in order]}]
for l, name in tabs.items():
    rows = [{'tool': t, 'value': sums.middle(runs, l, 'app', t)} for t in order]
    limit = next(r['ideal'] for r in runs if (r['line'], r['what']) == (l, 'app'))
    race.append({'name': name, 'about': f'{l}: seconds for an app, shorter is better. The line itself allows {limit:.1f} s. The middle of {rounds} rounds on simulated lines.',
                 'rows': sorted(rows, key=lambda r: r['value'] or 1e9)})
real = json.loads((root / 'bench/results.json').read_text())['runs']
mb = lambda n: f'{n / 1e6:.1f} MB' if n < 1e7 else f'{n / 1e6:.0f} MB'
ups = ''
for f in dict.fromkeys(r['file'] for r in real if r['kind'] == 'update'):
    a, b = ([r['network_bytes'] for r in real if r['kind'] == 'update' and r['file'] == f and r['tool'].startswith(t)][0] for t in ('aria2', ('superf', 'fetchless')))
    name = html.escape(f.replace(', latest two', ''))
    ups += f'<li><span>{name}</span><i style="--w:100%"></i><b>{mb(a)}</b><i class="us" style="--w:{max(1, min(100, b / a * 100)):.1f}%"></i><b class="us">{mb(b)}</b></li>'
us = 'Superfetcher'
first, second = order[:2]
assert first == us, 'rewrite the headline: it is no longer true'
rank = lambda k: sorted(total, key=lambda t: -score[t][k]).index(us) + 1
headline = f'First of {len(order)} in the everyday test'
verdict = (f'Ten lines, ten everyday troubles, {len(order)} downloaders. Superfetcher scores {total[first]:.0f} of 100, the next best, {second}, {total[second]:.0f}. '
           'On a clean line everyone is close, because the line is the limit. The difference is the bad days.')
# One row per tool, one square per trouble.
grid = ''
right = {t: sum(r['verdict'] == 'right' for r in troubles if r['tool'] == t) for t in order}
for t in sorted(order, key=lambda t: -score[t][1]):
    cells, good = '', 0
    for m, what in situations.items():
        v = max((r['verdict'] for r in troubles if (r['tool'], r['situation']) == (t, m)), key=['right', 'gave up', 'WRONG FILE'].index)
        good += v == 'right'
        said = {'right': 'the right file', 'gave up': 'gave up', 'WRONG FILE': 'a wrong file, called a success'}[v]
        cells += f'<i role="cell" class="{ {"right": "", "gave up": "gave", "WRONG FILE": "wrong"}[v] }" title="{html.escape(what)}. {t}: {said}."></i>'
    grid += f'<div role="row"{" class=us" if t == us else ""}><span role="rowheader">{t}</span>{cells}<b role="cell">{good}/{len(situations)}</b></div>'
fill = {'dog': part('dog').replace(' hidden', ''), 'leap': (site / 'leap.svg').read_text(), 'got-it': (site / 'got-it.svg').read_text(), 'qr': (site / 'qr.svg').read_text(), 'race': json.dumps(race),
        'updates': ups, 'troubles': grid, 'headline': headline, 'verdict': verdict, 'logo': part('logo')}
text = (site / 'template.html').read_text()
# The rules and the raw results are on the site itself, so the links work before a release too.
text = text.replace('https://github.com/ksmostofa/superfetcher/blob/main/docs/BENCHMARK.md', 'rules.txt').replace('https://github.com/ksmostofa/superfetcher/blob/main/bench/v1.json', 'results.json')
# --soon: the page is ahead of the release people can download, and says so.
if '--soon' in sys.argv:
    def swap(pattern, new):
        global text
        text, n = re.subn(pattern, lambda m: new, text, flags=re.S)
        assert n, pattern
    later = '<div class="box"><span>Comes with version 0.2, soon.</span></div>'
    swap(r' Or <a href="[^"]*">take a package</a>[^<]*', '')
    swap(r'It adds the app to your (Start )?menu\.', 'Then run <code>superfetcher app</code>.')
    for os in ('android', 'iphone', 'browser'):
        swap(rf'(?<=<div class="way" data-for="{os}" hidden>).*?(?=</div>\n)', later)
    swap(r'(?=\n  \{\{leap\}\})', '\n  <p class="small soon">This page, with its results, shows version 0.2, which is nearly ready. Today you get 0.1.0: fast, safe downloads and small updates, but not yet torrents, videos, races, phones or the browser button.</p>')
for k, v in fill.items():
    text = text.replace('{{' + k + '}}', v)
assert '{{' not in text, text[text.index('{{'):][:40]
(out / 'index.html').write_text(text)
for a, b in (('ui/icon.svg', 'icon.svg'), ('ui/inter.woff2', 'inter.woff2'), ('docs/app.png', 'app.png'), ('docs/race.png', 'race.png'), ('docs/phone.png', 'phone.png'), ('install.sh', 'install'), ('install.ps1', 'install.ps1'), ('site/card.png', 'card.png'), ('docs/BENCHMARK.md', 'rules.txt'), ('bench/v1.json', 'results.json')):
    if (root / a).exists():
        shutil.copy(root / a, out / b)
if '--soon' in sys.argv:  # 0.1.0 has no "setup": it is not in a menu yet
    for f in ('install', 'install.ps1'):
        t = (out / f).read_text()
        t = re.sub(r'(?m)^.*superfetcher(\.exe)?" setup\n(echo\n)?', '', t).replace('Open it from your app menu, or run', 'Run').replace('Open it from the Start menu, or run', 'Run')
        assert ' setup' not in t
        (out / f).write_text(t)
(out / '_headers').write_text("/rules.txt\n  Content-Type: text/plain; charset=utf-8\n/install\n  Content-Type: text/plain; charset=utf-8\n/install.ps1\n  Content-Type: text/plain; charset=utf-8\n/*\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: no-referrer\n")

# README: the same numbers as tables.
sys.argv = ['score.py', str(root / 'bench/v1.json')]
with contextlib.redirect_stdout(io.StringIO()) as table:
    sums.main()
up = ['| Update | aria2 | Superfetcher |', '|---|---:|---:|']
for f in dict.fromkeys(r['file'] for r in real if r['kind'] == 'update'):
    a, b = ([r['network_bytes'] for r in real if r['kind'] == 'update' and r['file'] == f and r['tool'].startswith(t)][0] for t in ('aria2', ('superf', 'fetchless')))
    up.append(f'| {f} | {mb(a)} | {mb(b)} |')
version = re.search(r'^version = "(.*)"', (root / 'Cargo.toml').read_text(), re.M)[1]
readme = (site / 'README.template.md').read_text()
for k, v in {'VERDICT': verdict, 'RACE': table.getvalue().strip(), 'UPDATES': '\n'.join(up), 'ROUNDS': str(rounds), 'VERSION': version}.items():
    readme = readme.replace(f'@{k}@', v)
(root / 'README.md').write_text(readme)
print('built', sum(f.stat().st_size for f in out.iterdir()) // 1000, 'KB')
