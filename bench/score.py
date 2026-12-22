#!/usr/bin/env python3
"""Turns raw results into the four scores of docs/BENCHMARK.md.

  python3 bench/score.py FOLDER_OR_FILES...      prints Markdown"""
import json, pathlib, statistics as st, sys

files = [f for a in sys.argv[1:] for f in ([pathlib.Path(a)] if pathlib.Path(a).is_file() else sorted(pathlib.Path(a).rglob('*.json')))]
runs, troubles, about = [], [], {}
for f in files:
    d = json.loads(f.read_text())
    if isinstance(d, list):
        runs += d
    elif 'situations' in d:
        about, troubles = d['situations'], troubles + d['runs']
names = list(dict.fromkeys([r['tool'] for r in runs] + [r['tool'] for r in troubles]))
mean = lambda x: 100 * st.mean(x) if x else None
score = {}
for t in names:
    speed = [r for r in runs if r['tool'] == t and r['what'] != 'call']
    call = [r for r in runs if r['tool'] == t and r['what'] == 'call']
    bad = [r for r in troubles if r['tool'] == t]
    cells = dict.fromkeys((r['line'], r['what']) for r in speed)
    # Each line and file counts once, however many rounds it had.
    s = [st.median(min(1, r['ideal'] / r['seconds']) if r['ok'] else 0 for r in speed if (r['line'], r['what']) == c) for c in cells]
    want = sum(r['bytes'] for r in speed if r['ok']) + sum(16_000_000 for r in bad if r['verdict'] == 'right')
    got = sum(max(r['bytes'], r['received']) for r in speed if r['ok']) + sum(max(16_000_000, r['sent']) for r in bad if r['verdict'] == 'right')
    score[t] = [mean(s), mean([r['verdict'] == 'right' for r in bad]), 100 * want / got if got else None, mean([r['on_time'] or 0 for r in call])]
whole = lambda v: st.mean(v) if None not in v else None
order = sorted(names, key=lambda t: -(whole(score[t]) or sum(x or 0 for x in score[t]) / 4))
num = lambda v: '' if v is None else f'{v:.0f}'
print('| | Tool | Overall | Speed | Reliability | Data | Manners |\n|---:|---|---:|---:|---:|---:|---:|')
for n, t in enumerate(order, 1):
    print(f'| {n} | {t} | **{num(whole(score[t]))}** | ' + ' | '.join(num(v) for v in score[t]) + ' |')
for what, title in (('app', 'Seconds for an app (ten seconds of the line)'), ('document', 'Seconds for a document (2 MB)')):
    lines = list(dict.fromkeys(r['line'] for r in runs if r['what'] == what))
    print(f'\n**{title}**\n\n| Line | Limit | ' + ' | '.join(order) + ' |\n|---|---:|' + '---:|' * len(order))
    for l in lines:
        got = {t: [r for r in runs if (r['line'], r['what'], r['tool']) == (l, what, t)] for t in order}
        mid = {t: st.median(r['seconds'] for r in g) for t, g in got.items() if g and sum(r['ok'] for r in g) * 2 > len(g)}
        best = min(mid.values(), default=0)
        limit = next(r['ideal'] for r in runs if r['line'] == l and r['what'] == what)
        cell = lambda t: '' if not got[t] else 'failed' if t not in mid else f'**{mid[t]:.2f}**' if mid[t] <= best * 1.03 else f'{mid[t]:.2f}'
        print(f'| {l} | {limit:.2f} | ' + ' | '.join(cell(t) for t in order) + ' |')
if troubles:
    print('\n**Trouble: seconds until the right file**\n\n| What happens | ' + ' | '.join(order) + ' |\n|---|' + '---:|' * len(order))
    for m, text in about.items():
        row = []
        for t in order:
            r = [x for x in troubles if x['tool'] == t and x['situation'] == m]
            worst = max((x['verdict'] for x in r), key=['right', 'gave up', 'WRONG FILE'].index, default='')
            row.append(f"{st.median(x['seconds'] for x in r):.1f}" if worst == 'right' else worst)
        print(f'| {text} | ' + ' | '.join(row) + ' |')
