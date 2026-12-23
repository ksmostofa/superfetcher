#!/usr/bin/env python3
"""Writes a standalone page with sample data: demo.py OUT [theme] [light|dark] [empty|settings|files|send|words|ask|race:FILE]"""
import base64, json, pathlib, sys
ui = pathlib.Path(__file__).parent
out, theme, mode, what = (sys.argv[1:] + ['superfetcher', 'dark', ''][len(sys.argv) - 2:])[:4]
M = 1_000_000
items = [
    dict(id=1, name='gradle-8.10.2-bin.zip', state='done', size=137*M, reused_bytes=113*M, network_bytes=24*M, seconds=26, verified_against='published'),
    dict(id=2, name='model.safetensors', state='done', size=548*M, reused_bytes=548*M, network_bytes=0, seconds=.4, verified_against='published'),
    dict(id=9, name='Wi-Fi password: correct horse battery', text='Wi-Fi password: correct horse battery', state='done', size=37, **{'from': 'Pixel 10'}),
    dict(id=3, name='nightly-build.tar.gz', state='failed', error='The server has no such file'),
    dict(id=4, name='ubuntu-26.04-desktop-amd64.iso', state='waiting'),
    dict(id=5, name='blender-5.1-linux-x64.tar.xz', state='paused', done=96*M, total=361*M),
    dict(id=6, name='dataset-2026-12.parquet', state='active', done=702*M, total=1130*M, bytes_per_second=8_400_000, seconds_left=51),
    dict(id=10, name='Holiday photos', state='active', size=1840*M, link='https://fetchlink.pages.dev/AbCdEf1234#k', times=2),
    dict(id=7, name='Inter-4.1.zip', state='active', done=9*M, total=34*M, bytes_per_second=3_100_000, seconds_left=8),
    dict(id=8, name='Open textbooks', state='active', done=41*M, total=212*M, bytes_per_second=5_200_000, seconds_left=33, only='1,3', files=[dict(name='Algebra.pdf', size=96*M), dict(name='Biology.pdf', size=310*M), dict(name='Chemistry.pdf', size=116*M), dict(name='extras/cover.jpg', size=2*M)]),
]
for i in items: i['url'] = '' if i.get('link') else 'https://example.com/' + i['name']
data = dict(items=[] if what in ('empty', 'video') else items, settings=dict(dir='/home/you/Downloads', at_once=3))
peers = [dict(name='Pixel 10', kind='mobile', app='LocalSend', address='192.168.1.23'), dict(name='MacBook', kind='desktop', app='Superfetcher', address='192.168.1.31'), dict(name='Living room PC', kind='desktop', app='Superfetcher', address='192.168.1.40')]
data['nearby'] = dict(on=True, name='Studio', peers=peers, ask=dict(id=7, what='Holiday photos', count=212, size=1840*M, sure=True, **{'from': 'MacBook'}) if what == 'ask' else None)
h = (ui / 'index.html').read_text()
h = h.replace('inter.woff2', 'data:font/woff2;base64,' + base64.b64encode((ui / 'inter.woff2').read_bytes()).decode())
h = h.replace('<link rel="stylesheet" href="tokens.css">', '<style>' + (ui / 'tokens.css').read_text() + '</style>').replace('<link rel="icon" href="icon.svg">', '')
raced = json.loads(pathlib.Path(what.split(':', 1)[1]).read_text()) if what.startswith('race:') else {}
boot = f"window.THEMES={(ui / 'themes.json').read_text()};window.DEMO=async p=>p==='add'?{{added:1}}:p==='race'?{json.dumps(raced)}:{json.dumps(data)};try{{localStorage.theme={theme!r};localStorage.mode={mode!r}}}catch{{}}"
h = h.replace('<script>', '<script>' + boot + '</script><script>', 1)
if what == 'video': h = h.replace('</body>', "<script>setTimeout(()=>{const u=document.querySelector('#url');u.value='https://www.youtube.com/watch?v=jNQXAC9IVRw';u.oninput()},300)</script></body>")
if raced: h = h.replace('</body>', "<script>setTimeout(()=>document.querySelector('#flag').click(),300)</script></body>")
if what == 'files': h = h.replace('</body>', "<script>setTimeout(()=>document.querySelector('[title=\"Choose files\"]').click(),500)</script></body>")
if what == 'words': h = h.replace('</body>', "<script>setTimeout(()=>{document.querySelector('#give').click();document.querySelector('[data-pick=text]').click()},300)</script></body>")
if what == 'send': h = h.replace('</body>', "<script>setTimeout(()=>document.querySelector('#give').click(),300)</script></body>")
if what == 'settings': h = h.replace('</body>', "<script>setTimeout(()=>document.querySelector('#gear').click(),300)</script></body>")
pathlib.Path(out).write_text(h)
