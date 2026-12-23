"""How each downloader is run. One place, so it is easy to check and correct.

Every tool gets the options its own manual gives for fast downloads on
unreliable lines. A tool that is not installed is skipped, and named."""
import os, pathlib, shutil, sys

HERE = pathlib.Path(__file__).resolve().parent
ME = HERE.parent / 'target' / os.environ.get('PROFILE_DIR', 'release') / 'superfetcher'
RIVALS = pathlib.Path(os.environ.get('RIVALS', pathlib.Path.home() / '.cache/fl-bench/rivals'))
find = lambda *names: next((str(x) for n in names for x in sorted(RIVALS.glob(n))), None) or next((w for n in names if (w := shutil.which(n.split('/')[-1]))), 'missing')
CHROME = shutil.which('google-chrome') or shutil.which('chromium') or 'missing'

# tool: (url, folder, file name) -> command
TOOLS = {
    # --fresh forgets what earlier runs taught it
    'Superfetcher': lambda u, d, f: [str(ME), '-q', '--fresh', '-o', f'{d}/{f}', u],
    'curl': lambda u, d, f: ['/usr/bin/curl', '-qfsSL', '-C', '-', '--retry', '20', '--retry-all-errors', '--retry-delay', '1', '-o', f'{d}/{f}', u],
    'wget': lambda u, d, f: ['/usr/bin/wget', '-q', '-c', '--tries=20', '--waitretry=1', '--retry-connrefused', '--read-timeout=15', '-O', f'{d}/{f}', u],
    'aria2': lambda u, d, f: ['aria2c', '--no-conf', '-q', '-c', '-x16', '-s16', '-k1M', '--max-tries=20', '--retry-wait=1', '--file-allocation=none', '-d', d, '-o', f, u],
    'Aria2 Next': lambda u, d, f: [find('aria2next/aria2-next-*-linux-x86_64'), '--no-conf', '-q', '-c', '-x16', '-s16', '-k1M', '--max-tries=20', '--retry-wait=1', '--file-allocation=none', '-d', d, '-o', f, u],
    'axel': lambda u, d, f: [find('axel/usr/bin/axel'), '-q', '-n', '16', '-o', f'{d}/{f}', u],
    'Hydra': lambda u, d, f: [find('hydra/*/hydra'), '-q', '-O', f'{d}/{f}', u],
    'Surge': lambda u, d, f: [find('surge/surge'), 'fetch', '--on-exists', 'rename', '-o', d, '--filename', f, u],
    'FluxDown': lambda u, d, f: [find('fluxdown/*/fluxdown'), 'add', '--local', '-d', d, '-o', f, u],
    # Names the file itself, after the address
    'Gopeed': lambda u, d, f: [find('gopeed/gopeed'), '-D', d, u],
    'MDM': lambda u, d, f: ['/bin/sh', str(HERE / 'mdm.sh'), find('mdm/*/misterdownloadmanager-cli'), d, f, u],
    'FDM': lambda u, d, f: [sys.executable, str(HERE / 'fdm.py'), find('fdm/opt/freedownloadmanager/fdm'), u, d],
    # Asks what to do with a name that has no ending
    'IDM': lambda u, d, f: [sys.executable, str(HERE / 'idm.py'), find('idm'), u, d, f if '.' in f else f + '.bin'],
    'Chrome': lambda u, d, f: [sys.executable, str(HERE / 'chrome.py'), CHROME, u, d],
}


def installed(name):
    cmd = TOOLS[name]('u', 'd', 'f')
    return bool(shutil.which(cmd[2] if cmd[0] in (sys.executable, '/bin/sh') else cmd[0])) or name == 'IDM' and any(pathlib.Path(cmd[2]).glob('pre/drive_c/*/Internet Download Manager/IDMan.exe'))


def pick(part=''):
    """The tools whose name contains one of these comma-separated parts."""
    want = [t for t in TOOLS if any(p.strip().lower() in t.lower() for p in part.split(','))]
    for t in want:
        if not installed(t):
            print(f'not installed, so not tested: {t}', flush=True)
    have = [t for t in want if installed(t)]
    if os.environ.get('ALL') and have != want:
        sys.exit('some are missing')
    if not have:
        sys.exit('nothing to test')
    return have
