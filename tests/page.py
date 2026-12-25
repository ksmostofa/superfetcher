#!/usr/bin/env python3
"""The app's page, used by hand in a real browser: rules, the order, whole websites. page.py PROGRAM [FOLDER FOR PICTURES]. Needs selenium and Chrome."""
import http.server, json, os, pathlib, subprocess, sys, tempfile, threading, time
from selenium import webdriver
from selenium.webdriver.common.action_chains import ActionChains
from selenium.webdriver.common.by import By
from selenium.webdriver.common.keys import Keys
from selenium.webdriver.support.ui import Select
me, d = str(pathlib.Path(sys.argv[1]).resolve()), pathlib.Path(tempfile.mkdtemp())
shots = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else None
bin = d / 'bin'; bin.mkdir(); web = d / 'web'; web.mkdir()
(web / 'index.html').write_text('<!doctype html><title>A small site</title><link rel=stylesheet href=a.css><a href=two.html>Two</a>')
(web / 'two.html').write_text('<!doctype html><title>Two</title>Second page'); (web / 'a.css').write_text('body{color:red}')
for n, code in (('yt-dlp', 1), ('gallery-dl', 64)): (bin / n).write_text(f'#!/bin/sh\necho "ERROR: Unsupported URL: x" >&2\nexit {code}\n'); (bin / n).chmod(0o755)
os.environ.update(HOME=str(d), XDG_DATA_HOME=str(d / 'data'), SUPERFETCHER_DOWNLOADS=str(d / 'out'), SUPERFETCHER_SILENT='1', PATH=f'{bin}:{os.environ["PATH"]}')


class H(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a): super().__init__(*a, directory=str(web))
    def do_GET(self):
        if 'slow' in self.path: time.sleep(600)
        super().do_GET()
    def log_message(self, *a): pass


s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H); s.daemon_threads = True; threading.Thread(target=s.serve_forever, daemon=True).start()
at = f'http://127.0.0.1:{s.server_port}'
app = subprocess.Popen([me, 'app', '--no-open'], stdout=subprocess.PIPE, text=True); url = app.stdout.readline().strip()
o = webdriver.ChromeOptions()
for a in ('--headless=new', '--no-sandbox', '--window-size=900,900', '--lang=en'): o.add_argument(a)
if pathlib.Path('/usr/bin/chromium').exists(): o.binary_location = '/usr/bin/chromium'
b = webdriver.Chrome(options=o); one = lambda q: b.find_element(By.CSS_SELECTOR, q)
def state(): return json.loads(subprocess.run([me, 'rule', '--json'], capture_output=True, text=True).stdout)['rules']
def ok(what, f, secs=15):
    for _ in range(secs * 5):
        try:
            if f(): return print('ok   ', what, flush=True)
        except Exception as e: last = e
        time.sleep(.2)
    print('FAIL ', what, locals().get('last', '')); shot('failed'); raise SystemExit(1)
def shot(n):
    if shots: time.sleep(.4); b.save_screenshot(str(shots / f'{n}.png'))


try:
    b.get(url); ok('the page is there', lambda: one('#gear').is_displayed())
    one('#gear').click(); one('#ruled button').click(); box = one('#rules form input')
    box.send_keys('nonsense', Keys.ENTER); ok('nonsense is no rule', lambda: 'example.com' in one('#note').text and not state())
    box.clear(); box.send_keys('https://www.Example.com/some/page', Keys.ENTER); ok('an address becomes its site', lambda: one('.law b').text == 'example.com')
    pick = lambda n: Select(b.find_elements(By.CSS_SELECTOR, '.law[open] select')[n])
    pick(0).select_by_visible_text('1'); ok('one at a time', lambda: state() == [{'at': 'example.com', 'at-once': 1}])
    time.sleep(1); ok('it stays open', lambda: pick(1)); pick(1).select_by_value('2000000'); ok('its own speed', lambda: state()[0]['limit'] == 2000000)
    b.execute_script("const t=document.querySelectorAll('.law[open] input[type=time]');t[0].value='23:00';t[1].value='07:30';t[1].onchange()"); ok('its own hours', lambda: state()[0].get('hours') == '23:00-07:30')
    box = one('#rules form input'); box.send_keys('.iso', Keys.ENTER); ok('.iso means *.iso', lambda: one('.law[open] b').text == '*.iso')
    where = one('.law[open] .field input'); where.send_keys(str(d / 'images'), Keys.TAB); ok('its own folder', lambda: any(r.get('dir') == str(d / 'images') for r in state()))
    shot('rules')
    [x for x in b.find_elements(By.CSS_SELECTOR, '.law') if 'example.com' in x.text][0].find_element(By.CSS_SELECTOR, 'summary button').click(); ok('a rule can go', lambda: [r['at'] for r in state()] == ['*.iso'])
    time.sleep(1); one('.law[open] .field input').clear(); ok('and goes when it says nothing', lambda: not state())
    one('#rules [data-close]').click()

    one('#url').send_keys(at + '/'); ok('a page offers its whole website', lambda: 'Save the whole website' in one('#offer').text and 'A small site' in one('#offer').text); shot('website')
    [x for x in b.find_elements(By.CSS_SELECTOR, '#offer button') if 'whole' in x.text][0].click()
    ok('and is saved with its pages', lambda: len(list((d / 'out').rglob('two.html'))) == 1 and len(list((d / 'out').rglob('a.css'))) == 1, 30)

    for n in 'abcdef': one('#url').send_keys(f'{at}/slow-{n}.bin', Keys.ENTER); ok(f'{n} is in the list', lambda: f'slow-{n}.bin' in one('#groups').text)
    names = lambda: [x.text for x in b.find_elements(By.CSS_SELECTOR, 'li[data-state=waiting] .name')]
    ok('three wait', lambda: names() == ['slow-d.bin', 'slow-e.bin', 'slow-f.bin'])
    li = lambda n: [x for x in b.find_elements(By.CSS_SELECTOR, 'li[data-state=waiting]') if n in x.text][0]
    # The mouse picks it up; from there Chrome wants to be told by its own protocol.
    mid = lambda e: dict(x=e.rect['x'] + 60, y=e.rect['y'] + e.rect['height'] / 2 - b.execute_script('return scrollY')); cdp = b.execute_cdp_cmd
    cdp('Input.setInterceptDrags', {'enabled': True}); f, t = mid(li('slow-f')), mid(li('slow-d'))
    mouse = lambda kind, p, **k: cdp('Input.dispatchMouseEvent', dict(type=kind, button='left', clickCount=1, **p, **k))
    mouse('mousePressed', f, buttons=1)
    for n in range(1, 8): mouse('mouseMoved', dict(x=f['x'], y=f['y'] - n * 3), buttons=1)
    for kind in ('dragEnter', 'dragOver', 'dragOver', 'drop'): cdp('Input.dispatchDragEvent', dict(type=kind, data=dict(items=[], dragOperationsMask=16), **t)); time.sleep(.2); kind == 'dragOver' and shot('drag')
    mouse('mouseReleased', t); cdp('Input.setInterceptDrags', {'enabled': False})
    ok('dragged to the front', lambda: names()[0] == 'slow-f.bin'); shot('order')
    ActionChains(b).move_to_element(li('slow-e')).perform(); li('slow-e').find_element(By.CSS_SELECTOR, '[title="Download first"]').click(); ok('and with the button', lambda: names()[0] == 'slow-e.bin')
    ok('no two parts share a name', lambda: b.execute_script("const n=[...document.querySelectorAll('[id]')].map(e=>e.id);return n.length===new Set(n).size"))
    b.execute_script("api('nearby',{on:true}).then(poll)"); time.sleep(2); (d / 'gift.txt').write_text('for you'); other = {**os.environ, 'HOME': str(d / 'other'), 'XDG_DATA_HOME': str(d / 'other')}
    giver = subprocess.Popen([me, 'send', str(d / 'gift.txt'), '--to', '127.0.0.1'], env=other)
    ok('who asks and what is coming can be read', lambda: 'gift.txt' in one('#ask').text and '7 B' in one('#ask').text and 'wants to send you' in one('#who').text); shot('ask')
    [x for x in b.find_elements(By.CSS_SELECTOR, '#ask button') if x.text == 'Accept'][0].click(); ok('and it arrives', lambda: giver.poll() == 0 and (d / 'out/gift.txt').read_text() == 'for you')
    begun = time.time(); app.terminate(); app.wait(20); ok('it closes at once although the server is silent', lambda: time.time() - begun < 5)
    print('passed')
finally: b.quit(); app.kill()
