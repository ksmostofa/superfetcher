#!/usr/bin/env python3
"""Experiment: how small can an update of a package compressed as one block get,
if someone publishes a patch, and can the exact original file be rebuilt?

Arch packages, two consecutive versions each. A patch is made from the old
unpacked contents to the new ones. The result is compressed again and must
have the publisher's SHA-256, or the experiment counts as failed."""
import hashlib, json, os, re, subprocess, sys, urllib.request
A = 'https://archive.archlinux.org/packages/{0[0]}/{0}/'
sha = lambda p: hashlib.file_digest(open(p, 'rb'), 'sha256').hexdigest()
run = lambda c: subprocess.run(c, shell=True, capture_output=True, text=True)
total = [0, 0, 0]
for name in sys.argv[1:]:
    try:
        page = urllib.request.urlopen(A.format(name)).read().decode()
        found = re.findall(r'href="(%s-[^"]*\.pkg\.tar\.zst)">.*?(\d\d-\w{3}-\d{4} \d\d:\d\d)' % re.escape(name), page)
        import time
        found.sort(key=lambda f: time.strptime(f[1], '%d-%b-%Y %H:%M'))
        old, new = found[-2][0], found[-1][0]
        for f, to in ((old, 'old'), (new, 'new')):
            urllib.request.urlretrieve(A.format(name) + f, to + '.zst')
        run('zstd -dqf --long=31 old.zst -o old.tar; zstd -dqf --long=31 new.zst -o new.tar')
        run('zstd -qf -19 --long=31 --patch-from=old.tar new.tar -o patch')
        size, patch = os.path.getsize('new.zst'), os.path.getsize('patch')
        # Which settings did the packager use? The right ones reproduce the file exactly.
        exact = None
        for args in ('-T0 --ultra -20', '-T2 --ultra -20', '--ultra -20 --single-thread', '-T0 -19', '-T0 --ultra -22', '-T0 --ultra -20 --long', '-T0 -18', '-T0'):
            for how in ('zstd -c -q %s < new.tar > try.zst', 'zstd -c -q %s --stream-size=%d < new.tar > try.zst'):
                run(how % args if '%d' not in how else how % (args, os.path.getsize('new.tar')))
                if sha('try.zst') == sha('new.zst'):
                    exact = args
                    break
            if exact:
                break
        total[0] += size; total[1] += patch; total[2] += bool(exact)
        print(f'{new:60} {size/1e6:8.1f} MB  patch {patch/1e6:7.2f} MB  {size/patch:7.1f}x  exact: {exact}', flush=True)
    except Exception as e:
        print(name, 'skipped:', repr(e)[:120], flush=True)
print(f'together {total[0]/1e6:.0f} MB -> {total[1]/1e6:.1f} MB = {total[0]/max(total[1],1):.1f}x; rebuilt exactly: {total[2]}')
