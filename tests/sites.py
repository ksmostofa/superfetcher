#!/usr/bin/env python3
"""The real sites, without any login: what `look` finds at a public post, and whether it then arrives.
sites.py PROGRAM [NAME...]. Sites and posts change, so this is run by hand and not on every push."""
import concurrent.futures as cf, json, os, pathlib, shutil, signal, subprocess, sys, tempfile, time
me, only = str(pathlib.Path(sys.argv[1]).resolve()), [a.lower() for a in sys.argv[2:]]
POSTS = [
    ('YouTube video', 'https://www.youtube.com/watch?v=jNQXAC9IVRw'),
    ('YouTube short', 'https://www.youtube.com/shorts/BGQWPY4IigY'),
    ('X video', 'https://x.com/NASA/status/1545048530187960320'),
    ('X photo', 'https://twitter.com/supernaturepics/status/604341487988576256'),
    ('X photo 2', 'https://x.com/BarackObama/status/266031293945503744'),
    ('Instagram reel', 'https://www.instagram.com/reel/Chunk8-jurw/'),
    ('Instagram post', 'https://www.instagram.com/p/CUbHfhpswxt/'),
    ('Facebook video', 'https://www.facebook.com/watch/?v=10153231379946729'),
    ('TikTok video', 'https://www.tiktok.com/@scout2015/video/6718335390845095173'),
    ('Pinterest pin', 'https://www.pinterest.com/pin/664281013778109217/'),
    ('Pinterest pin 2', 'https://www.pinterest.com/pin/1066579036809010484/'),
    ('LinkedIn video', 'https://www.linkedin.com/posts/mishalkhawaja_sendinblueviews-toronto-digitalmarketing-ugcPost-6850898786781339649-mM20'),
    ('Reddit video', 'https://www.reddit.com/r/videos/comments/6rrwyj/that_small_heart_attack/'),
    ('Reddit photos', 'https://www.reddit.com/r/lavaporn/comments/2a00np/'),
    ('Vimeo video', 'https://vimeo.com/76979871'),
    ('SoundCloud', 'https://soundcloud.com/ethmusic/lostin-powers-she-so-heavy'),
    ('Bluesky post', 'https://bsky.app/profile/bsky.app/post/3l6oveex3ii2l'),
    ('Dailymotion', 'https://www.dailymotion.com/video/x5kesuj'),
    ('Twitch clip', 'https://clips.twitch.tv/FaintLightGullWholeWheat'),
    ('Bilibili', 'https://www.bilibili.com/video/BV13x41117TL'),
    ('Imgur', 'https://imgur.com/A61SaA1'),
    ('Tumblr', 'https://tatianamaslanydaily.tumblr.com/post/54196191430'),
]
d = pathlib.Path(tempfile.mkdtemp())
env = dict(os.environ, HOME=str(d), XDG_DATA_HOME=str(d / 'data'), XDG_CACHE_HOME=str(d / 'cache'), SUPERFETCHER_SILENT='1', SUPERFETCHER_DOWNLOADS=str(d / 'app'))
def run(*a, wait=100):
    try: r = subprocess.run([me, *a], env=env, capture_output=True, text=True, timeout=wait)
    except subprocess.TimeoutExpired: return 'too slow', {}
    last = next((json.loads(l) for l in reversed(r.stdout.splitlines()) if l.startswith('{')), {})
    return r.returncode, last or {'message': r.stderr.strip()[-200:]}
def one(p):
    name, url = p; begun = time.monotonic(); code, v = run('look', '--json', url); looked = time.monotonic() - begun
    if code or not v.get('known'): return name, 'NO', f"{looked:.0f} s", v.get('message') or v.get('error') or 'does not know it'
    out = d / 'out' / name.replace(' ', '-'); out.mkdir(parents=True)
    has = ', '.join(filter(None, [f"{len(v['picks'])} sizes" if v['picks'] else '', 'sound' if v['sound'] is not None else '', f"{len(v['photos'])} photos" if v['photos'] else '', f"{v['list']} videos" if v['list'] else '']))
    if v['photos'] and not v['picks']: code, r = run('--json', '-d', str(out), '--raw', v['photos'][0]['url'])
    else: code, r = run('--json', '-d', str(out), *(['--quality', '360'] if v['picks'] else ['--audio']), url)
    got = [f for f in out.rglob('*') if f.is_file() and not any(q.startswith('.') for q in f.relative_to(out).parts)]
    kinds = [subprocess.run(['file', '-b', '--mime-type', f], capture_output=True, text=True).stdout.strip() for f in got]
    good = code == 0 and kinds and all(k.split('/')[0] in ('video', 'audio', 'image') or k == 'application/octet-stream' and f.suffix == '.ts' for k, f in zip(kinds, got))
    return name, 'ok' if good else 'NO', f'{looked:.0f} s', f"{has}; got {sum(f.stat().st_size for f in got) / 1e6:.1f} MB {' '.join(kinds)} {'' if good else r.get('message', '')}"
todo = [p for p in POSTS if not only or any(o in p[0].lower() for o in only)]
app = subprocess.Popen([me, 'app', '--no-open'], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); time.sleep(1)
signal.signal(signal.SIGTERM, lambda *a: sys.exit(1))
try:
    first = one(todo[0]); rows = [first]; print(*first, sep=' | ', flush=True)  # alone: it fetches the tools
    with cf.ThreadPoolExecutor(3) as pool:
        for r in pool.map(one, todo[1:]): rows.append(r); print(*r, sep=' | ', flush=True)
    print(sum(r[1] == 'ok' for r in rows), 'of', len(rows))
finally:
    app.terminate(); app.wait(); shutil.rmtree(d, ignore_errors=True)
