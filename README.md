<img src="site/deliver.svg" width="260" align="right" alt="A spotted dog bringing back a red frisbee">

# Superfetcher

**Fetches fast. Fetches less.**

One box for any link: files, videos, music, playlists and torrents. It checks what it can, survives bad connections, and when you update something, it fetches only what changed. For people and AI agents.

```sh
curl -fsSL https://superfetcher.pages.dev/install | sh
```

That is for Linux and Mac. On Windows, in PowerShell: `irm https://superfetcher.pages.dev/install.ps1 | iex`. For Android, take [the app](https://github.com/ksmostofa/superfetcher/releases/latest/download/superfetcher-android.apk). With Rust: `cargo install --git https://github.com/ksmostofa/superfetcher`.

```sh
superfetcher https://example.com/big.zip     # download, or resume, one file
superfetcher --audio https://youtu.be/...    # only the sound of a video
superfetcher "magnet:?xt=..."                # a torrent
superfetcher race                            # race every downloader you have, on your network
superfetcher app                             # open the app
superfetcher setup                           # add it to your app menu and browser
superfetcher mcp                             # give an AI agent a download tool
```

![The app](docs/app.png)

## What it does

- **Takes any link.** Files, magnet links, `.torrent` and Metalink files need nothing else; FTP uses the curl your system has. Videos, music and playlists from the many sites [yt-dlp](https://github.com/yt-dlp/yt-dlp) knows work once yt-dlp is installed. If part of a playlist is unavailable, it tells you which.
- **Every browser.** [A button](#the-browser-button) sends any link, or takes over downloads over 10 MB, including from sites you are logged in to. The browser's own download is cancelled only after Superfetcher has accepted it. In Safari and others, [a bookmark](https://superfetcher.pages.dev/#get) sends the page you are on.
- **Only what you want.** Pick files from a torrent, even while it runs. Choose a video's quality, its subtitles, or just the sound.
- **Out of your way.** A queue, a speed limit you can change at any time, downloads at night, and proxies.
- **Your phone too.** On Android, share any link to the app. Or, on any phone, turn on *Use on your phone* on your computer, scan the code, and add links or save finished files over your own Wi-Fi.
- **Fetches only the difference.** For ZIP-based files (`.zip`, `.whl`, `.jar`, `.apk` and others) it finds the parts an older version on your disk already has. [How that works](#how-updates-work).
- **Checks what it gets.** It looks up SHA-256 checksums from GitHub, PyPI, Hugging Face, response headers and checksum files. A wrong file is never kept.
- **Doesn't give up.** It resumes after a crash or lost Wi-Fi, replaces connections that stall, and backs off when a server is busy. Expired link? Paste the new one and it continues.
- **Needs no settings.** It measures how many connections help and uses that many.
- **Never half a file.** A file appears under its name only when it is complete.
- **Asks for nothing.** No account, no tracking. The app runs on your computer and listens only there, unless you turn on phone access.

## Speed

Ten lines, ten everyday troubles, 10 downloaders. Superfetcher scores 93 of 100, the next best, Hydra, 87. On a clean line everyone is close, because the line is the limit. The difference is the bad days.

| | Tool | Overall | Speed | Reliability | Data | Manners |
|---:|---|---:|---:|---:|---:|---:|
| 1 | Superfetcher | **93** | 75 | 100 | 99 | 97 |
| 2 | Hydra | **87** | 59 | 90 | 99 | 99 |
| 3 | axel | **87** | 74 | 80 | 98 | 94 |
| 4 | FluxDown | **85** | 57 | 90 | 97 | 98 |
| 5 | Gopeed | **85** | 56 | 90 | 98 | 97 |
| 6 | Surge | **83** | 47 | 90 | 99 | 98 |
| 7 | aria2 | **83** | 59 | 80 | 98 | 95 |
| 8 | wget | **82** | 48 | 80 | 100 | 100 |
| 9 | Chrome | **80** | 40 | 80 | 99 | 100 |
| 10 | curl | **79** | 48 | 70 | 99 | 100 |

**Seconds for an app (ten seconds of the line)**

| Line | Limit | Superfetcher | Hydra | axel | FluxDown | Gopeed | Surge | aria2 | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Phone, 4G | 10.64 | **11.09** | 15.13 | **10.97** | 11.54 | 12.06 | 19.22 | 12.04 | 67.60 | 76.69 | 62.71 |
| Cable | 10.53 | **10.64** | **10.71** | **10.67** | **10.90** | 11.02 | 12.35 | 11.98 | **10.60** | 11.59 | **10.61** |
| Fibre | 10.49 | 11.90 | **10.68** | **10.67** | 10.87 | **10.78** | 15.31 | 15.04 | **10.54** | 15.04 | **10.54** |
| Slow DSL | 10.56 | **10.64** | **10.84** | **10.73** | **10.82** | 10.92 | 10.89 | **10.72** | **10.55** | **10.77** | **10.55** |
| Host with 4 connections at most | 10.53 | **10.68** | **10.71** | 11.01 | 16.57 | 14.08 | 11.85 | 11.11 | **10.61** | 11.01 | **10.61** |
| Busy cafe Wi-Fi | 10.61 | **11.36** | 18.58 | **11.11** | 11.92 | 12.43 | 26.96 | 12.52 | 72.09 | 73.12 | 74.36 |
| Another continent | 11.12 | **13.87** | 48.28 | 16.94 | 16.17 | 22.12 | 32.22 | 21.14 | failed | failed | failed |
| Satellite, high orbit | 12.26 | **19.64** | 23.30 | 23.58 | 36.99 | 23.89 | 30.86 | 24.64 | 23.05 | 23.46 | 23.06 |
| Satellite, low orbit | 10.59 | **12.46** | 62.82 | 17.37 | 35.58 | 19.55 | 31.20 | 19.77 | failed | failed | failed |
| Host with 1 MB/s per connection | 10.53 | **10.97** | 31.39 | **10.68** | 12.86 | 11.06 | 12.85 | 11.84 | 125.07 | 125.50 | 125.07 |

**Seconds for a document (2 MB)**

| Line | Limit | Superfetcher | Hydra | axel | FluxDown | Gopeed | Surge | aria2 | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Phone, 4G | 0.85 | **1.10** | 1.35 | 1.39 | 3.71 | 2.36 | 3.70 | 1.78 | 1.80 | 2.72 | 2.76 |
| Cable | 0.24 | 0.34 | 0.36 | **0.28** | 0.41 | 0.68 | 0.59 | 0.49 | 0.32 | 0.40 | 0.32 |
| Fibre | 0.06 | **0.11** | 0.14 | 0.15 | 0.18 | 0.32 | 0.30 | 0.15 | **0.11** | 0.27 | **0.11** |
| Slow DSL | 2.89 | **2.94** | 3.01 | 3.05 | 2.98 | 3.15 | 3.12 | 2.98 | **2.89** | 3.02 | **2.89** |
| Host with 4 connections at most | 0.24 | 0.41 | 0.36 | 0.76 | 0.40 | 0.71 | 0.59 | 0.48 | **0.32** | 0.62 | **0.32** |
| Busy cafe Wi-Fi | 1.82 | 2.87 | 2.56 | **2.29** | 9.97 | 5.10 | 10.72 | 5.45 | 9.82 | 11.37 | 9.23 |
| Another continent | 0.83 | **1.61** | 2.51 | 1.80 | 2.10 | 3.90 | 3.17 | 2.98 | 2.00 | 2.27 | 2.05 |
| Satellite, high orbit | 2.22 | **4.23** | 7.94 | 4.40 | 5.53 | 9.83 | 8.07 | 7.47 | 5.45 | 5.56 | 5.45 |
| Satellite, low orbit | 0.30 | 0.97 | **0.84** | **0.84** | 4.56 | 1.38 | 3.65 | 1.66 | 3.51 | 2.28 | 2.24 |
| Host with 1 MB/s per connection | 0.24 | 0.51 | 0.65 | **0.29** | 2.15 | 1.33 | 2.35 | 1.20 | 2.07 | 2.28 | 2.08 |

**Trouble: seconds until the right file**

| What happens | Superfetcher | Hydra | axel | FluxDown | Gopeed | Surge | aria2 | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Nothing goes wrong | 4.2 | 4.1 | 4.1 | 4.3 | 4.4 | 4.5 | 4.2 | 4.1 | 4.8 | 4.2 |
| The computer loses power halfway | 4.7 | 6.5 | 6.5 | 6.7 | 6.8 | 6.7 | 6.6 | 4.5 | 7.7 | 4.5 |
| Wi-Fi drops out for 6 seconds | 10.0 | 8.6 | 7.9 | 9.5 | 8.0 | 10.8 | 10.4 | 10.2 | 16.3 | 12.0 |
| The server hangs up every 1.5 MB | 4.2 | 4.4 | 4.1 | 4.8 | 4.3 | 5.5 | 4.2 | 14.3 | gave up | gave up |
| One connection goes quiet and stays quiet | 4.9 | 5.4 | 45.5 | 7.3 | 16.9 | 4.3 | 10.7 | 4.2 | 4.8 | 4.2 |
| The server refuses more than 3 connections | 4.2 | 4.2 | 4.5 | 8.2 | 7.8 | 4.8 | 5.2 | 4.2 | 4.9 | 4.1 |
| The server cannot resume | 4.2 | 4.2 | 4.1 | 4.4 | 4.3 | 4.6 | 4.5 | 4.1 | 4.9 | 4.1 |
| The file is replaced while downloading | 8.9 | 4.2 | 4.1 | 6.4 | 4.3 | 4.4 | 4.2 | 4.1 | 4.8 | 4.2 |
| An older file with the same name is already there | 4.2 | 4.1 | gave up | 4.2 | 4.6 | 4.3 | WRONG FILE | WRONG FILE | 4.9 | WRONG FILE |
| The file arrives damaged, and a checksum is published beside it | 4.2 | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE |

Middle result of 3 rounds; bold is the best, or within 3% of it. These are simulated lines on a GitHub server. [The rules](docs/BENCHMARK.md) were written before the first run, and [every single result](bench/v1.json) is public.

**Check it on your own network:** press the stopwatch in the app, or run `superfetcher race`. It races every downloader it finds on your computer, with the same real files, in random order. To repeat the table above, fork the project and press *Run workflow*.

On a clean line no program can beat the line, so good downloaders are close to each other. Updates are where it differs:

| Update | aria2 | Superfetcher |
|---|---:|---:|
| Termux 0.118.2 to 0.118.3 | 35 MB | 36 MB |
| Gradle 8.10.1 to 8.10.2 | 146 MB | 22 MB |
| transformers, latest two | 16 MB | 0.7 MB |
| scipy, latest two | 37 MB | 16 MB |
| ruff, latest two | 12 MB | 11 MB |

Bytes received by the network card, including overhead. Some updates save little: everything changed, or the publisher offers no checksum.

## The browser button

`superfetcher setup` prepares it and prints the folder it is in. Until it is in the browser stores, load it once by hand:

- **Chrome, Edge, Brave, Vivaldi, Opera, Arc and other relatives:** open `chrome://extensions`, turn on *Developer mode*, choose *Load unpacked* and pick that folder.
- **Firefox:** only signed extensions stay installed, and ours is not signed yet. Use [the bookmark](https://superfetcher.pages.dev/#get).
- **Safari:** use the bookmark.

## For agents and scripts

`superfetcher mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server with one tool, `download`:

```json
{ "mcpServers": { "superfetcher": { "command": "superfetcher", "args": ["mcp"] } } }
```

`--json` prints one object per line and ends with `done` or `error`. Running the same command again resumes.

| Exit code | Meaning |
|---|---|
| 0 | Done |
| 1 | Network or server problem; try again |
| 2 | Wrong usage |
| 3 | The server has no such file |
| 4 | Wrong checksum; the file was discarded |
| 5 | Disk problem |
| 130 | Interrupted; can be resumed |

## How updates work

A ZIP ends with a list of its contents, including a checksum for each file inside. Superfetcher reads only that list from the server and compares it with an older version you have. It copies what matches, downloads the rest, and rebuilds the small headers in between.

That result is treated as a guess. It is accepted only if the whole file matches the SHA-256 its publisher announced. If there is no published checksum, nothing is reused. If the guess is wrong, those parts are downloaded after all.

## Limits

- Files packed as one block (`.tar.gz`, `.tar.zst`, most Linux packages) are downloaded in full.
- ZIPs over 4 GB are downloaded in full.
- No uploads. No iPhone app yet, and no videos in the Android app.
- Torrents are shared while they download and stop when done; it does not keep seeding.
- The browser button is not in the browser stores yet, so it is loaded by hand once.
- Young software: version 0.1.0.

## Contributing

Bug reports with a link that fails are the most useful thing you can send. [DEVELOPING.md](DEVELOPING.md) explains the code.

MIT licensed. The [Inter](https://rsms.me/inter/) font is under the SIL Open Font License.
