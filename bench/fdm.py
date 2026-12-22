"""Downloads one file with Free Download Manager: python3 fdm.py FDM URL FOLDER

FDM has a window and no command line, so it is given the link the way its own
browser extension gives it: through the helper program that comes with FDM.
Its window is drawn on a screen that is not there. Three settings are changed:
"do not ask me about each download", "keep both files", and the folder. Prints the seconds from
"here is a link" to "finished", so the time FDM needs to start is not held
against it. Run again after a crash, it opens FDM and lets it carry on."""
import json, os, pathlib, sqlite3, struct, subprocess, sys, time

fdm, url, folder = sys.argv[1:]
born = time.monotonic()
home = pathlib.Path(os.environ['HOME'])
config, data = (pathlib.Path(os.environ.get(k) or home / d) for k, d in (('XDG_CONFIG_HOME', '.config'), ('XDG_DATA_HOME', '.local/share')))
env = {k: v for k, v in os.environ.items() if k not in ('DISPLAY', 'WAYLAND_DISPLAY', 'DBUS_SESSION_BUS_ADDRESS')} | {'QT_QPA_PLATFORM': 'offscreen'}
config.mkdir(parents=True, exist_ok=True)
(config / 'user-dirs.dirs').write_text(f'XDG_DOWNLOAD_DIR="{folder}"\n')
store = data / 'Softdeluxe/Free Download Manager/db.sqlite'
opts = dict(env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def ask(what):
    try:
        with sqlite3.connect(f'file:{store}?mode=ro', uri=True, timeout=1) as c:
            return c.execute(what).fetchall()
    except sqlite3.Error:
        return []


def helper():
    """The browser's side of the conversation. Returns once FDM answers."""
    h = subprocess.Popen([str(pathlib.Path(fdm).parent / 'wenativehost'), 'chrome-extension://ahmpjcflkgiildlgicmcieglgoilbfdp/'], stdin=subprocess.PIPE, **{**opts, 'stdout': subprocess.PIPE})
    say(h, id='1', type='handshake', handshake=dict(api_version='1', browser='Chrome'))
    while hear(h).get('id') != '1':
        pass
    return h


def say(h, **m):
    b = json.dumps(m).encode()
    h.stdin.write(struct.pack('=I', len(b)) + b)
    h.stdin.flush()


def hear(h):
    return json.loads(h.stdout.read(struct.unpack('=I', h.stdout.read(4))[0]))


def start():
    return subprocess.Popen([fdm, '--hidden'], stdin=subprocess.DEVNULL, **opts)


p = start()
if not store.exists():  # the first start makes the settings, the second uses ours
    while not ask('select 1 from Settings'):
        time.sleep(.1)
    time.sleep(1)
    p.terminate()
    p.wait()
    with sqlite3.connect(store) as c:
        c.executemany('insert or replace into Settings values (?, ?)', [('SilentModeForNewDownloads', '1'), ('ExistingFileReaction', '0')])
    c.close()
    p = start()
h = helper()
time.sleep(3)  # it answers before it is ready; someone who uses it has it open already
look = lambda: {(f.name, f.stat().st_ino, f.stat().st_mtime) for f in pathlib.Path(folder).iterdir()}
before, begin = look(), time.monotonic()
print('open after', round(begin - born, 3), flush=True)
if not ask('select 1 from downloads'):
    say(h, id='2', type='create_downloads', create_downloads=dict(downloads=[dict(
        url=url, originalUrl=url, httpReferer='', userAgent='', httpCookies='', youtubeChannelVideosDownload=0)]))
code = 1
while p.poll() is None:
    time.sleep(.01)
    try:
        now = look()
    except FileNotFoundError:  # it was renamed as we looked
        continue
    if now - before and not any(n.endswith('.fdmdownload') for n, *_ in now):
        code = 0
        break
print('seconds', round(time.monotonic() - begin, 3), flush=True)
h.kill()
p.kill()
p.wait()
sys.exit(code)
