"""Downloads one file with Google Chrome: python3 chrome.py CHROME URL FOLDER

Prints the seconds from "go to this address" to "download finished", so the
time Chrome needs to start is not held against it."""
import json, os, subprocess, sys, tempfile, time

chrome, url, folder = sys.argv[1:]
born = time.monotonic()
to_r, to_w = os.pipe()
from_r, from_w = os.pipe()
home = tempfile.TemporaryDirectory(prefix='chrome-', ignore_cleanup_errors=True)


def pipes():  # Chrome listens on 3 and answers on 4
    a, b = os.dup(to_r), os.dup(from_w)
    os.dup2(a, 3)
    os.dup2(b, 4)


p = subprocess.Popen([chrome, '--headless=new', '--no-sandbox', '--remote-debugging-pipe', '--no-first-run', '--disable-gpu',
                      '--disable-background-networking', '--disable-component-update', f'--user-data-dir={home.name}', 'about:blank'],
                     preexec_fn=pipes, close_fds=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
os.close(from_w)
buf, code, begin = b'', 1, None


def say(n, method, **params):
    os.write(to_w, json.dumps(dict(id=n, method=method, params=params)).encode() + b'\0')


def hear():
    global buf
    while b'\0' not in buf:
        more = os.read(from_r, 65536)
        if not more:
            raise EOFError
        buf += more
    one, buf = buf.split(b'\0', 1)
    return json.loads(one)


try:
    say(1, 'Browser.setDownloadBehavior', behavior='allow', downloadPath=folder, eventsEnabled=True)
    while hear().get('id') != 1:
        pass
    begin = time.monotonic()
    print('open after', round(begin - born, 3), flush=True)
    say(2, 'Target.createTarget', url=url)
    while True:
        m = hear()
        state = m.get('params', {}).get('state') if m.get('method') == 'Browser.downloadProgress' else None
        if state in ('completed', 'canceled'):
            code = state != 'completed'
            break
except EOFError:
    pass
if begin:
    print('seconds', round(time.monotonic() - begin, 3), flush=True)
p.kill()
p.wait()
home.cleanup()
sys.exit(code)
