"""Downloads one file with Internet Download Manager: python3 idm.py WINE_FOLDER URL FOLDER FILE

IDM is a Windows program, so here it runs in Wine, with its windows drawn
nowhere. It gets the command its own manual gives: idman /n /q /d URL /p FOLDER
/f FILE. The clock starts at its first connection, not when it is opened, so
neither its start nor Wine's is held against it. get-rivals.sh installs it."""
import os, pathlib, shutil, socket, struct, subprocess, sys, time, urllib.parse

wine, url, folder, name = sys.argv[1:]
wine, born = pathlib.Path(wine), time.monotonic()
mine, ready = pathlib.Path(os.environ['HOME'], 'wine'), wine / 'pre'
if not mine.exists():  # a fresh IDM each time; Windows itself is shared
    (mine / 'drive_c').mkdir(parents=True)
    for f in ready.iterdir():
        if f.name != 'drive_c':
            shutil.copytree(f, mine / f.name, symlinks=True) if f.is_dir() and not f.is_symlink() else shutil.copy2(f, mine / f.name, follow_symlinks=False)
    for f in (ready / 'drive_c').iterdir():
        (mine / 'drive_c' / f.name).symlink_to(f) if f.name == 'windows' else shutil.copytree(f, mine / 'drive_c' / f.name, symlinks=True)
env = {k: v for k, v in os.environ.items() if k not in ('DISPLAY', 'WAYLAND_DISPLAY')} | {
    'USER': 'bench', 'WINEPREFIX': str(mine), 'WINEDEBUG': '-all', 'WINEDLLOVERRIDES': 'winemenubuilder.exe,winebrowser.exe=d;mscoree,mshtml='}
out = dict(env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
# In the foreground, so that it ends with us: without it every Windows program ends too
server = subprocess.Popen([wine / 'bin/wineserver', '-f', '-p'], **out)
time.sleep(.2)
p = subprocess.Popen([wine / 'bin/wine', r'C:\Program Files (x86)\Internet Download Manager\IDMan.exe', '/n', '/q', '/d', url, '/p', 'Z:' + folder.replace('/', '\\'), '/f', name], **out)
u = urllib.parse.urlparse(url)
there = '%08X:%04X' % (struct.unpack('=I', socket.inet_aton(u.hostname))[0], u.port)
file, begin, code = pathlib.Path(folder, name), None, 1
old = file.stat().st_mtime if file.exists() else None


def files():
    for f in os.scandir(f'/proc/{server.pid}/fd'):
        try:
            yield os.readlink(f.path)
        except OSError:
            pass


while True:
    if not begin and any(l.split()[2] == there and l.split()[3] != '06' for l in open('/proc/net/tcp').readlines()[1:]):
        begin = time.monotonic()
        print('open after', round(begin - born, 3), flush=True)
    new = [f for f in pathlib.Path(folder).iterdir() if f != file or f.stat().st_mtime != old]
    if begin and new and not any(f.startswith(folder) for f in files()):
        code = 0
        break
    if p.poll() is not None or server.poll() is not None:
        break
    time.sleep(.005 if begin else .001)
print('seconds', round(time.monotonic() - (begin or born), 3), flush=True)
server.kill()
server.wait()
for f in pathlib.Path('/proc').glob('[0-9]*/environ'):  # everything else that ran in this Windows
    try:
        if f'WINEPREFIX={mine}\0'.encode() in f.read_bytes():
            os.kill(int(f.parent.name), 9)
    except OSError:
        pass
p.wait()
sys.exit(code)
