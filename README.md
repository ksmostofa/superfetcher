<img src="site/deliver.svg" width="260" align="right" alt="A spotted dog bringing back a red frisbee">

# Superfetcher

**Fetches fast. Fetches less.**

One box for any link: files, videos, music, playlists and torrents. It checks what it can, survives bad connections, and when you update something, it fetches only what changed. For people and AI agents.

```sh
curl -fsSL https://superfetcher.pages.dev/install | sh
```

Linux and Mac. For Windows, take the zip from [Releases](https://github.com/ksmostofa/superfetcher/releases/latest). With Rust: `cargo install --git https://github.com/ksmostofa/superfetcher`.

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
- **A browser button.** Send any link, or let it take over downloads over 10 MB, including from sites you are logged in to. The browser's own download is cancelled only after Superfetcher has accepted it. For Chrome-family browsers; Firefox is prepared but not yet tested or signed.
- **Only what you want.** Pick files from a torrent, even while it runs. Choose a video's quality, its subtitles, or just the sound.
- **Out of your way.** A queue, a speed limit you can change at any time, downloads at night, and proxies.
- **Your phone too.** Turn on *Use on your phone*, scan the code, and add links or save finished files over your own Wi-Fi.
- **Fetches only the difference.** For ZIP-based files (`.zip`, `.whl`, `.jar`, `.apk` and others) it finds the parts an older version on your disk already has. [How that works](#how-updates-work).
- **Checks what it gets.** It looks up SHA-256 checksums from GitHub, PyPI, Hugging Face, response headers and checksum files. A wrong file is never kept.
- **Doesn't give up.** It resumes after a crash or lost Wi-Fi, replaces connections that stall, and backs off when a server is busy. Expired link? Paste the new one and it continues.
- **Needs no settings.** It measures how many connections help and uses that many.
- **Never half a file.** A file appears under its name only when it is complete.
- **Asks for nothing.** No account, no tracking. The app runs on your computer and listens only there, unless you turn on phone access.

## Speed

Ten lines, ten everyday troubles, 10 downloaders. Superfetcher scores 90 of 100, the next best, Hydra, 87. On a clean line everyone is close, because the line is the limit. The difference is the bad days.

| | Tool | Overall | Speed | Reliability | Data | Manners |
|---:|---|---:|---:|---:|---:|---:|
| 1 | Superfetcher | **90** | 68 | 100 | 99 | 94 |
| 2 | Hydra | **87** | 59 | 90 | 99 | 99 |
| 3 | axel | **86** | 72 | 80 | 98 | 94 |
| 4 | FluxDown | **86** | 57 | 90 | 97 | 98 |
| 5 | Gopeed | **85** | 56 | 90 | 98 | 95 |
| 6 | aria2 | **83** | 62 | 80 | 99 | 93 |
| 7 | Surge | **83** | 47 | 90 | 99 | 97 |
| 8 | wget | **82** | 47 | 80 | 100 | 99 |
| 9 | Chrome | **80** | 41 | 80 | 99 | 100 |
| 10 | curl | **79** | 49 | 70 | 99 | 99 |

**Seconds for an app (ten seconds of the line)**

| Line | Limit | Superfetcher | Hydra | axel | FluxDown | Gopeed | aria2 | Surge | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Phone, 4G | 10.64 | **11.31** | 15.84 | **11.06** | 11.55 | 11.89 | 11.82 | 20.23 | 70.26 | 63.00 | 62.75 |
| Cable | 10.53 | **10.63** | **10.81** | **10.69** | **10.84** | **10.92** | 11.91 | 12.35 | **10.61** | 11.59 | **10.61** |
| Fibre | 10.49 | **10.83** | **10.62** | **10.68** | **10.74** | **10.78** | 14.30 | 14.55 | **10.53** | 14.24 | **10.54** |
| Slow DSL | 10.56 | 11.34 | **10.72** | **10.70** | **10.80** | 11.20 | **10.81** | 10.89 | **10.55** | **10.81** | **10.56** |
| Host with 4 connections at most | 10.53 | **10.75** | **10.81** | 11.08 | 16.56 | 17.49 | 12.89 | 12.35 | **10.60** | 11.67 | **10.61** |
| Busy cafe Wi-Fi | 10.61 | **11.52** | 19.49 | **11.32** | 12.52 | 13.40 | 12.85 | 27.32 | 70.64 | 68.53 | 70.59 |
| Another continent | 11.12 | **14.67** | 59.13 | 19.14 | 15.44 | 21.16 | 19.86 | 30.97 | failed | failed | failed |
| Satellite, high orbit | 12.26 | **20.78** | 22.89 | 24.03 | 37.18 | 25.52 | 24.16 | 33.12 | 23.06 | 23.16 | 23.06 |
| Satellite, low orbit | 10.59 | **12.01** | 65.91 | 17.23 | 34.64 | 19.19 | 18.49 | 27.45 | failed | failed | failed |
| Host with 1 MB/s per connection | 10.53 | **10.64** | 31.40 | **10.69** | 12.76 | 11.07 | 11.20 | 12.10 | 125.07 | 125.17 | 125.07 |

**Seconds for a document (2 MB)**

| Line | Limit | Superfetcher | Hydra | axel | FluxDown | Gopeed | aria2 | Surge | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Phone, 4G | 0.85 | 2.13 | **1.16** | 1.59 | 3.70 | 1.55 | 1.58 | 3.96 | 3.73 | 3.15 | 1.51 |
| Cable | 0.24 | 0.33 | 0.35 | **0.28** | 0.39 | 0.62 | 0.49 | 0.59 | 0.32 | 0.44 | 0.32 |
| Fibre | 0.06 | **0.11** | 0.14 | 0.15 | 0.16 | 0.33 | 0.13 | 0.30 | **0.11** | 0.21 | **0.11** |
| Slow DSL | 2.89 | **2.91** | 3.09 | 3.09 | 3.02 | 3.20 | **2.96** | 3.12 | **2.88** | 3.00 | **2.89** |
| Host with 4 connections at most | 0.24 | **0.32** | 0.35 | 0.76 | 0.55 | 0.66 | 0.49 | 0.71 | **0.32** | 0.54 | **0.32** |
| Busy cafe Wi-Fi | 1.82 | 13.08 | 3.64 | **2.40** | 11.12 | 6.46 | 4.86 | 11.74 | 9.39 | 10.67 | 8.73 |
| Another continent | 0.83 | 2.04 | 2.26 | **1.81** | 3.19 | 3.75 | 2.80 | 3.18 | 3.10 | 2.10 | 2.25 |
| Satellite, high orbit | 2.22 | 5.45 | 7.94 | **4.40** | 5.53 | 9.92 | 7.46 | 8.08 | 5.45 | 5.64 | 5.45 |
| Satellite, low orbit | 0.30 | 1.75 | 0.84 | 0.84 | 0.74 | 1.97 | **0.65** | 1.16 | 1.37 | 2.38 | 4.90 |
| Host with 1 MB/s per connection | 0.24 | 2.07 | 0.66 | **0.28** | 2.16 | 1.38 | 1.11 | 2.34 | 2.07 | 2.28 | 2.08 |

**Trouble: seconds until the right file**

| What happens | Superfetcher | Hydra | axel | FluxDown | Gopeed | aria2 | Surge | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Nothing goes wrong | 4.1 | 4.2 | 4.1 | 4.2 | 4.4 | 4.1 | 4.3 | 4.1 | 4.6 | 4.1 |
| The computer loses power halfway | 6.5 | 6.4 | 6.5 | 6.6 | 6.9 | 6.4 | 6.7 | 4.5 | 7.4 | 4.5 |
| Wi-Fi drops out for 6 seconds | 9.1 | 8.6 | 7.9 | 9.4 | 8.1 | 10.4 | 10.6 | 10.1 | 15.8 | 11.8 |
| The server hangs up every 1.5 MB | 4.1 | 4.4 | 4.1 | 4.8 | 4.3 | 4.1 | 5.5 | 14.2 | gave up | gave up |
| One connection goes quiet and stays quiet | 4.5 | 5.4 | 45.1 | 7.3 | 16.8 | 10.5 | 4.3 | 4.1 | 4.5 | 4.1 |
| The server refuses more than 3 connections | 4.2 | 4.1 | 4.4 | 8.2 | 6.0 | 5.2 | 4.6 | 4.1 | 4.6 | 4.1 |
| The server cannot resume | 4.1 | 4.2 | 4.2 | 4.3 | 4.3 | 4.4 | 4.3 | 4.1 | 4.6 | 4.1 |
| The file is replaced while downloading | 8.9 | 4.1 | 4.1 | 6.4 | 4.3 | 4.1 | 4.3 | 4.1 | 4.6 | 4.1 |
| An older file with the same name is already there | 4.1 | 4.1 | gave up | 4.2 | 4.3 | WRONG FILE | 4.3 | WRONG FILE | 4.6 | WRONG FILE |
| The file arrives damaged, and a checksum is published beside it | 4.1 | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE |

Middle result of 3 rounds; bold is the best, or within 3% of it. These are simulated lines on a GitHub server. [The rules](docs/BENCHMARK.md) were written before the first run, and [every single result](bench/v1.json) is public.

**Check it on your own network:** press the stopwatch in the app, or run `superfetcher race`. It races every downloader it finds on your computer, with the same real files, in random order. To repeat the table above, fork the project and press *Run workflow*.

On a clean line no program can beat the line, so good downloaders are close to each other. Updates are where it differs:

| Update | aria2 | Superfetcher |
|---|---:|---:|
| Termux 0.118.2 to 0.118.3 | 35 MB | 36 MB |
| Gradle 8.10.1 to 8.10.2 | 169 MB | 22 MB |
| transformers, latest two | 17 MB | 0.7 MB |
| scipy, latest two | 39 MB | 16 MB |
| ruff, latest two | 14 MB | 11 MB |

Bytes received by the network card, including overhead. Some updates save little: everything changed, or the publisher offers no checksum.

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
- No uploads, and no app for phones themselves yet.
- Torrents are shared while they download and stop when done; it does not keep seeding.
- The browser button is not in the browser stores yet, so it is loaded by hand once.
- Young software: version 0.1.0.

## Contributing

Bug reports with a link that fails are the most useful thing you can send. [DEVELOPING.md](DEVELOPING.md) explains the code.

MIT licensed. The [Inter](https://rsms.me/inter/) font is under the SIL Open Font License.
