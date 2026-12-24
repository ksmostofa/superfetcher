# How the code fits together

| File | Job |
|---|---|
| `main.rs` | Options, and one download from start to finish |
| `fetch.rs` | Connections: how many, who fetches what, failures, speed limit |
| `net.rs` | HTTP requests, redirects, published checksums |
| `zip.rs` | Finds what an old and a new ZIP have in common |
| `index.rs` | Remembers finished downloads |
| `app.rs` | The queue and the local web page in `ui/` |
| `race.rs` | The race between downloaders on this computer |
| `torrent.rs`, `video.rs`, `ftp.rs` | Torrents (librqbit), videos (yt-dlp), FTP (curl) |
| `give.rs`, `clip.rs` | Sharing torrents afterwards, and links from the clipboard |
| `rules.rs`, `mirror.rs` | What goes for one site or kind of file, and saving whole websites |
| `tray.rs` | The icon near the clock |
| `metalink.rs` | Lists of files with mirrors and checksums |
| `deliver.rs` | Hands over what those three made, once it is complete |
| `browser.rs` | `superfetcher setup`, and the link with `extension/` |
| `mcp.rs` | The agent server |
| `ui.rs` | Progress in the terminal, logs and JSON |

Rules worth keeping:

- A file appears under its real name only when complete and, if a checksum is known, correct.
- Reuse is a guess until the published checksum of the whole file proves it.
- One connection's failure never slows another.
- Every bug found in the wild becomes a test in `tests/hostile.rs`.
- The look is defined in `ui/tokens.css` and `ui/themes.json`. `ui/check-contrast.py` must pass.
- Logins go only to servers the user named, never to a mirror or a redirect.

## Working on it

```sh
cargo test --profile quick              # everything, about a minute
sh bench/quick.sh 3 superf              # all ten lines at once, about a minute (Linux; PROFILE_DIR=quick)
python3 bench/life.py                   # the ten everyday troubles
python3 tests/sites.py target/quick/superfetcher   # the real sites: does each still work?
python3 ui/demo.py out.html             # the app's page with sample data
python3 site/build.py                   # the site and README.md, from bench/*.json
```

For the record, run the `benchmark` workflow. Its rules are in `docs/BENCHMARK.md`;
changing them means a new version number. Keep its results with
`python3 bench/score.py FOLDER --save bench/v1.json "date and run"`.

## Other devices

* **Android:** `android/` is a small app around the same program. `android/build.sh` builds it,
  `tests/android.sh` tries it on a phone or emulator that `adb` can see.
* **Browsers:** `tests/browsers.py` clicks real links in Firefox and Chrome with the button installed.
* **The page:** `tests/page.py` uses it by hand in Chrome. `tests/tray.sh` asks for the icon the way a Linux desktop does.
* **Mac and Windows:** `tests/links.sh` and `tests/windows.ps1`.
* **Packages:** `packages.yaml` makes the Debian, RPM, Arch and Alpine packages. `release.yml` installs
  each one in a container of its own system. It publishes only when a tag `v...` is pushed.
* **IDM and FDM** in the benchmark: `sh bench/get-rivals.sh ~/.cache/fl-bench/rivals`, then
  `PROFILE_DIR=quick sh bench/quick.sh 1 IDM`. One FDM at a time: it refuses to run twice.

**The site ahead of a release:** `python3 site/build.py --soon` marks what the public release does not have yet, and serves
installers that work with it. For the release itself, build without it.
