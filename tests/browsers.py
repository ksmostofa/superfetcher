#!/usr/bin/env python3
"""Real browsers with the button: a big download must end up with Superfetcher, and a small one must not."""
import functools, hashlib, http.server, json, os, pathlib, shutil, socketserver, subprocess, sys, tempfile, threading, time
from selenium import webdriver
root = pathlib.Path(__file__).resolve().parent.parent
me = root / 'target/quick/superfetcher'
seen = []


def serve(folder):
    class H(http.server.SimpleHTTPRequestHandler):
        def do_GET(self):
            seen.append((self.path, self.headers.get('User-Agent', ''), self.headers.get('Cookie', '')))
            if self.path == '/':
                self.send_response(200); self.send_header('Content-Type', 'text/html'); self.send_header('Set-Cookie', 'login=yes'); self.end_headers()
                return self.wfile.write(b'<a id=big href=/big.bin>big</a> <a id=small href=/small.bin>small</a>')
            if self.path == '/big.bin' and 'login=yes' not in self.headers.get('Cookie', ''):
                return self.send_error(403)
            super().do_GET()
        def copyfile(self, a, b):  # 8 MB/s: with no wait at all the browser is done before anyone can take over
            while p := a.read(80_000):
                b.write(p); time.sleep(.01)
        def log_message(self, *a): pass
    s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(H, directory=folder))
    threading.Thread(target=s.serve_forever, daemon=True).start()
    return f'http://127.0.0.1:{s.server_port}/'


def check(name, start):
    home = pathlib.Path(tempfile.mkdtemp())
    web, theirs = home / 'web', home / 'browser'
    web.mkdir(); theirs.mkdir()
    (web / 'big.bin').write_bytes(os.urandom(12_000_000)); (web / 'small.bin').write_bytes(os.urandom(1_000_000))
    for d in ('.mozilla', '.config/chromium', '.config/google-chrome'):
        (home / d).mkdir(parents=True)
    os.environ.update(HOME=str(home), XDG_DATA_HOME=str(home / 'data'), XDG_CONFIG_HOME=str(home / '.config'), SUPERFETCHER_SILENT='1')
    print(subprocess.run([me, 'setup'], capture_output=True, text=True).stdout)
    url, b = serve(web), start(home, theirs)
    try:
        time.sleep(2)
        for f in ('big', 'small'):
            b.get(url)
            b.find_element('id', f).click()
            time.sleep(1)
        ours = home / 'Downloads/big.bin'
        for _ in range(60):
            if ours.exists() and (theirs / 'small.bin').exists(): break
            time.sleep(.5)
        print(name, 'ours', os.listdir(home / 'Downloads') if (home / 'Downloads').exists() else None, 'theirs', os.listdir(theirs), seen[-6:])
        assert ours.read_bytes() == (web / 'big.bin').read_bytes(), 'the big file did not come through Superfetcher'
        assert not (theirs / 'big.bin').exists(), 'the browser downloaded it as well'
        assert (theirs / 'small.bin').read_bytes() == (web / 'small.bin').read_bytes()
        print(name, 'passed')
    finally:
        b.quit()
        subprocess.run(['pkill', '-f', f'{me} app'])


def firefox(home, theirs):
    o = webdriver.FirefoxOptions()
    for k, v in {'browser.download.folderList': 2, 'browser.download.dir': str(theirs), 'browser.helperApps.neverAsk.saveToDisk': 'application/octet-stream'}.items():
        o.set_preference(k, v)
    b = webdriver.Firefox(options=o)
    b.install_addon(shutil.make_archive(str(home / 'button'), 'zip', root / 'extension'), temporary=True)
    return b


def chromium(home, theirs):
    profile = home / 'profile'
    shutil.copytree(home / '.config/chromium/NativeMessagingHosts', profile / 'NativeMessagingHosts')
    o = webdriver.ChromeOptions()
    o.enable_bidi = o.enable_webextensions = True
    for a in (f'--user-data-dir={profile}', '--no-sandbox', '--no-first-run'):
        o.add_argument(a)
    o.add_experimental_option('prefs', {'download.default_directory': str(theirs), 'download.prompt_for_download': False})
    b = webdriver.Chrome(options=o)
    b.webextension.install(path=str(root / 'extension'))
    return b


wrong = []
for name, start in (('Firefox', firefox), ('Chrome', chromium)):
    if len(sys.argv) > 1 and sys.argv[1].lower() != name.lower(): continue
    try: check(name, start)
    except Exception as e: wrong.append(f'{name}: {type(e).__name__}: {str(e)[:600]}')
sys.exit('\n'.join(wrong) or 0)
