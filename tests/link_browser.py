#!/usr/bin/env python3
"""A link, opened in real browsers with nothing installed: one file, a folder, a message.
  python3 tests/link_browser.py PATH/TO/workerd|live chrome|firefox|safari..."""
import json, os, pathlib, shutil, subprocess, sys, tempfile, time, zipfile
from selenium import webdriver
root = pathlib.Path(__file__).resolve().parent.parent
me = next(p for p in (root / 'target/quick/superfetcher', root / 'target/quick/superfetcher.exe') if p.exists())
home = pathlib.Path(tempfile.mkdtemp())
live = sys.argv[1] == 'live'
at = 'https://fetchlink.pages.dev' if live else 'http://localhost:8797'
os.environ.update(HOME=str(home), XDG_DATA_HOME=str(home / 'data'), SUPERFETCHER_RELAY=at) if 'safari' not in sys.argv else os.environ.update(SUPERFETCHER_RELAY=at)


def share(*what):
    p = subprocess.Popen([me, 'send', '--link', '--json', '--name', 'Ann’s laptop', *map(str, what)], stdout=subprocess.PIPE, text=True, encoding='utf8')
    return p, json.loads(p.stdout.readline())['url']


def browser(name, to):
    if name == 'chrome':
        o = webdriver.ChromeOptions()
        for a in ('--headless=new', '--no-sandbox', '--window-size=420,800'): o.add_argument(a)
        o.add_experimental_option('prefs', {'download.default_directory': str(to)})
        if pathlib.Path('/usr/bin/chromium').exists(): o.binary_location = '/usr/bin/chromium'
        return webdriver.Chrome(options=o)
    if name == 'firefox':
        o = webdriver.FirefoxOptions(); o.add_argument('-headless')
        o.set_preference('browser.download.folderList', 2); o.set_preference('browser.download.dir', str(to))
        return webdriver.Firefox(options=o)
    return webdriver.Safari()


def wait(f, secs=90):
    for _ in range(secs * 4):
        if x := f(): return x
        time.sleep(.25)
    raise SystemExit('took too long')


def main():
    relay = subprocess.Popen(['sleep', '3600'] if live else [sys.argv[1], 'serve', str(root / 'link/test.capnp')])
    big = home / 'Big é.bin'; big.write_bytes(os.urandom(60_000_000))
    trip = home / 'Trip'; (trip / 'day 1').mkdir(parents=True)
    for i in range(3): (trip / f'day 1/{i} ü.jpg').write_bytes(os.urandom(2_500_000))
    (trip / 'empty.txt').write_bytes(b'')
    time.sleep(1)
    try:
        for name in sys.argv[2:]:
            to = pathlib.Path.home() / 'Downloads' if name == 'safari' else home / name
            to.mkdir(exist_ok=True)
            if os.environ.get('GITHUB_ACTIONS'):  # from an earlier run; never in somebody's own folder
                for old in (*to.glob('Big*'), *to.glob('Trip*'), *to.glob('out')): shutil.rmtree(old) if old.is_dir() else old.unlink()
            b = browser(name, to)
            text = lambda i: (lambda e: e.text if e.is_displayed() else '')(b.find_element('id', i))
            whole = lambda f: f.exists() and not list(to.glob('*.part')) and not list(to.glob('*.crdownload')) and not list(to.glob('*.download')) and f
            try:
                p, url = share(big)
                b.get(url); wait(lambda: text('go') == 'Download'); print(name, text('title'), '|', text('say'))
                b.save_screenshot(str(root / f'link-{name}-1.png'))
                b.find_element('id', 'go').click(); time.sleep(.6); b.save_screenshot(str(root / f'link-{name}-2.png'))
                wait(lambda: 'Done' in text('say') or print(text('say'))); f = wait(lambda: whole(to / 'Big é.bin')); time.sleep(1)
                assert f.read_bytes() == big.read_bytes(), 'not the same file'
                p.kill(); print(name, 'one file: right')
                p, url = share(trip)
                b.get(url); wait(lambda: text('go') == 'Download'); b.save_screenshot(str(root / f'link-{name}-3.png')); b.find_element('id', 'go').click()
                wait(lambda: 'Done' in text('say')); z = wait(lambda: whole(to / 'Trip.zip') or (to / 'Trip').is_dir() and to / 'Trip'); time.sleep(1)
                if z.is_file():
                    with zipfile.ZipFile(z) as x:
                        assert x.testzip() is None
                        x.extractall(to / 'out')
                else:  # Safari opens ZIPs by itself
                    (to / 'out').mkdir(exist_ok=True); z.rename(to / 'out/Trip')
                for f in trip.rglob('*'):
                    if f.is_file(): assert (to / 'out/Trip' / f.relative_to(trip)).read_bytes() == f.read_bytes(), f
                p.kill(); print(name, 'a folder: right')
                p, url = share('--text', 'Hello <b>you</b>')
                b.get(url); wait(lambda: text('text') == 'Hello <b>you</b>'); p.kill(); print(name, 'a message: right')
                b.get(url + 'x'); time.sleep(1); print(name, 'broken link:', text('title'))
            finally:
                b.quit()
    finally:
        relay.kill()


main()
