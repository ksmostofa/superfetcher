<img src="site/deliver.svg" width="260" align="right" alt="A spotted dog bringing back a red frisbee">

# Superfetcher

**Fetches fast. Fetches less.**

One box for any link: files, videos, music, playlists and torrents. It checks what it can, survives bad connections, and when you update something, it fetches only what changed. For people and AI agents.

```sh
curl -fsSL https://superfetcher.pages.dev/install | sh
```

That is for Linux and Mac. On Windows, in PowerShell: `irm https://superfetcher.pages.dev/install.ps1 | iex`.

Prefer a package? [Every release](https://github.com/ksmostofa/superfetcher/releases/latest) has `.deb` (Debian, Ubuntu), `.rpm` (Fedora, openSUSE), Arch and Alpine packages, for ordinary PCs, 32-bit PCs, ARM (Raspberry Pi too) and RISC-V, and a build for FreeBSD.

For Android, take [the app](https://github.com/ksmostofa/superfetcher/releases/latest/download/superfetcher-android.apk). With Rust: `cargo install --git https://github.com/ksmostofa/superfetcher`.

```sh
superfetcher https://example.com/big.zip     # download, or resume, one file
superfetcher --audio https://youtu.be/...    # only the sound of a video
superfetcher "magnet:?xt=..."                # a torrent
superfetcher race                            # race every downloader you have, on your network
superfetcher send photos/ --to "Pixel 10"    # to a phone or computer nearby
superfetcher send --text "a password"        # or just text
superfetcher receive                         # get files from one
superfetcher add https://example.com/a.zip   # put it in the app's list; also list, pause, set...
superfetcher app                             # open the app
superfetcher setup                           # add it to your app menu and browser
superfetcher mcp                             # give an AI agent all of this
```

![The app](docs/app.png)

## What it does

- **Takes any link.** Files, magnet links, `.torrent` and Metalink files need nothing else; FTP uses the curl your system has. Videos, music and playlists from the many sites [yt-dlp](https://github.com/yt-dlp/yt-dlp) knows work once yt-dlp is installed. If part of a playlist is unavailable, it tells you which.
- **Every browser.** [A button](#the-browser-button) sends any link, or takes over downloads over 10 MB, including from sites you are logged in to. The browser's own download is cancelled only after Superfetcher has accepted it. In Safari and others, [a bookmark](https://superfetcher.pages.dev/#get) sends the page you are on.
- **Only what you want.** Pick files from a torrent, even while it runs. Choose a video's quality, its subtitles, or just the sound.
- **Out of your way.** A queue, a speed limit you can change at any time, downloads at night, and proxies.
- **Your phone too.** On Android, share any link to the app. Or, on any phone, turn on *Use on your phone* on your computer, scan the code, and add links or save finished files over your own Wi-Fi.
- **Sends to the next room.** Files, folders and text, to any device with Superfetcher or [LocalSend](https://localsend.org) open on the same network. It also speaks Quick Share, which Android has built in: this computer shows up in the phone's own share menu. (Checked against rquickshare, not yet with a real phone.) A phone with neither scans a code and uses its browser. Between two Superfetchers a broken transfer goes on where it stopped, even after a crash.
- **Fetches only the difference.** For ZIP-based files (`.zip`, `.whl`, `.jar`, `.apk` and others) it finds the parts an older version on your disk already has. [How that works](#how-updates-work).
- **Checks what it gets.** It looks up SHA-256 checksums from GitHub, PyPI, Hugging Face, response headers and checksum files. A wrong file is never kept.
- **Doesn't give up.** It resumes after a crash or lost Wi-Fi, replaces connections that stall, and backs off when a server is busy. Expired link? Paste the new one and it continues.
- **Needs no settings.** It measures how many connections help and uses that many.
- **Never half a file.** A file appears under its name only when it is complete.
- **Asks for nothing.** No account, no tracking. The app runs on your computer and listens only there, unless you turn on phone access.

## Speed

Ten lines, ten everyday troubles, 14 downloaders. Superfetcher scores 94 of 100, the next best, IDM, 87. On a clean line everyone is close, because the line is the limit. The difference is the bad days.

| | Tool | Overall | Speed | Reliability | Data | Manners |
|---:|---|---:|---:|---:|---:|---:|
| 1 | Superfetcher | **94** | 80 | 100 | 99 | 98 |
| 2 | IDM | **87** | 66 | 90 | 96 | 96 |
| 3 | Hydra | **87** | 59 | 90 | 99 | 99 |
| 4 | FluxDown | **87** | 61 | 90 | 97 | 98 |
| 5 | axel | **87** | 75 | 80 | 98 | 94 |
| 6 | MDM | **86** | 72 | 80 | 98 | 95 |
| 7 | Aria2 Next | **86** | 72 | 80 | 98 | 93 |
| 8 | Gopeed | **85** | 57 | 90 | 98 | 95 |
| 9 | FDM | **84** | 64 | 80 | 95 | 96 |
| 10 | aria2 | **84** | 62 | 80 | 98 | 95 |
| 11 | Surge | **84** | 49 | 90 | 99 | 97 |
| 12 | wget | **82** | 47 | 80 | 100 | 100 |
| 13 | Chrome | **81** | 43 | 80 | 99 | 100 |
| 14 | curl | **79** | 48 | 70 | 99 | 100 |

**Seconds for an app (ten seconds of the line)**

| Line | Limit | Superfetcher | IDM | Hydra | FluxDown | axel | MDM | Aria2 Next | Gopeed | FDM | aria2 | Surge | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Phone, 4G | 10.64 | **11.21** | 11.65 | 17.20 | 11.45 | **10.91** | **11.02** | **10.97** | 11.99 | 11.38 | 11.75 | 16.73 | 68.81 | 64.73 | 68.86 |
| Cable | 10.53 | **10.58** | 11.07 | **10.71** | **10.87** | **10.70** | **10.73** | **10.69** | 10.95 | 11.00 | 11.36 | 11.60 | **10.61** | 11.09 | **10.61** |
| Fibre | 10.49 | 11.27 | 11.72 | **10.73** | 10.85 | **10.67** | 11.20 | **10.63** | **10.82** | 10.97 | 13.14 | 13.30 | **10.54** | 13.83 | **10.53** |
| Slow DSL | 10.56 | **10.71** | **10.79** | **10.79** | **10.80** | **10.71** | **10.85** | 11.08 | 10.98 | **10.78** | 10.90 | 10.89 | **10.55** | **10.74** | **10.56** |
| Host with 4 connections at most | 10.53 | **10.60** | 11.14 | **10.77** | 16.55 | 10.99 | 11.05 | **10.76** | 15.52 | 11.00 | **10.79** | 11.09 | **10.61** | **10.68** | **10.60** |
| Busy cafe Wi-Fi | 10.61 | 11.63 | 11.71 | 19.83 | 11.73 | 11.31 | **10.97** | 11.32 | 12.05 | 11.62 | 12.59 | 27.23 | 69.33 | 73.12 | 71.76 |
| Another continent | 11.12 | **13.49** | 17.34 | 51.58 | 15.30 | 15.87 | 16.57 | 17.39 | 21.45 | 22.93 | 19.22 | 28.47 | failed | failed | failed |
| Satellite, high orbit | 12.26 | **19.38** | 24.64 | 22.54 | 26.96 | 24.32 | 25.09 | 22.04 | 24.07 | 30.89 | 23.28 | 29.11 | 23.06 | 23.26 | 23.06 |
| Satellite, low orbit | 10.59 | **12.08** | 18.95 | 64.61 | 17.93 | 17.66 | 17.75 | 17.57 | 19.17 | 17.94 | 18.39 | 29.44 | failed | failed | failed |
| Host with 1 MB/s per connection | 10.53 | **10.64** | 12.51 | 31.39 | 12.74 | **10.68** | **10.76** | **10.69** | 11.08 | 11.24 | 10.97 | 11.85 | 125.07 | 125.12 | 125.07 |

**Seconds for a document (2 MB)**

| Line | Limit | Superfetcher | IDM | Hydra | FluxDown | axel | MDM | Aria2 Next | Gopeed | FDM | aria2 | Surge | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Phone, 4G | 0.85 | **1.09** | 1.40 | 1.28 | 2.30 | 1.35 | 1.30 | 1.47 | 1.82 | 1.84 | 1.59 | 3.95 | 3.39 | 2.44 | 1.85 |
| Cable | 0.24 | **0.27** | 0.42 | 0.35 | 0.36 | 0.28 | 0.39 | 0.33 | 0.62 | 0.49 | 0.48 | 0.59 | 0.31 | 0.36 | 0.31 |
| Fibre | 0.06 | **0.09** | 0.19 | 0.14 | 0.17 | 0.15 | 0.20 | 0.11 | 0.38 | 0.20 | 0.14 | 0.29 | 0.11 | 0.18 | 0.11 |
| Slow DSL | 2.89 | 3.20 | 3.08 | 3.01 | **2.95** | 3.01 | 3.17 | 3.17 | 3.17 | 3.06 | **2.96** | 3.12 | **2.89** | 2.98 | **2.89** |
| Host with 4 connections at most | 0.24 | 0.34 | 0.42 | 0.35 | 0.38 | 0.83 | 0.52 | 0.32 | 0.69 | 0.49 | 0.48 | 0.59 | **0.31** | 0.36 | **0.31** |
| Busy cafe Wi-Fi | 1.82 | 2.49 | 2.57 | 2.83 | 10.42 | 2.43 | **2.32** | 2.54 | 6.07 | 2.56 | 5.11 | 9.73 | 10.48 | 9.60 | 11.29 |
| Another continent | 0.83 | **1.59** | 2.94 | 2.48 | 2.05 | **1.63** | 1.74 | 1.71 | 3.70 | 3.11 | 2.77 | 3.18 | 2.05 | 4.23 | 2.44 |
| Satellite, high orbit | 2.22 | **3.79** | 7.35 | 6.07 | 5.50 | 4.40 | 4.49 | 4.71 | 9.82 | 8.46 | 7.45 | 8.07 | 5.45 | 5.49 | 5.45 |
| Satellite, low orbit | 0.30 | 0.58 | 0.78 | 0.74 | 1.79 | **0.56** | 0.61 | 1.18 | 1.18 | 0.97 | 1.74 | 4.15 | 2.97 | 1.93 | 1.59 |
| Host with 1 MB/s per connection | 0.24 | 0.38 | 0.78 | 0.66 | 2.13 | **0.28** | 0.41 | 0.74 | 1.35 | 0.66 | 1.11 | 2.34 | 2.07 | 2.13 | 2.07 |

**Trouble: seconds until the right file**

| What happens | Superfetcher | IDM | Hydra | FluxDown | axel | MDM | Aria2 Next | Gopeed | FDM | aria2 | Surge | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Nothing goes wrong | 4.3 | 4.3 | 4.1 | 4.2 | 4.1 | 4.3 | 4.2 | 4.3 | 4.4 | 4.1 | 4.3 | 4.1 | 4.2 | 4.1 |
| The computer loses power halfway | 4.7 | 6.6 | 6.4 | 6.6 | 6.5 | 5.8 | 6.5 | 6.9 | 3.9 | 6.4 | 6.7 | 4.4 | 6.7 | 4.5 |
| Wi-Fi drops out for 6 seconds | 8.8 | 8.4 | 8.5 | 9.4 | 7.9 | 8.9 | 8.2 | 8.0 | 9.4 | 10.2 | 10.6 | 10.1 | 15.1 | 11.8 |
| The server hangs up every 1.5 MB | 4.3 | 4.3 | 4.3 | 4.8 | 4.1 | 4.2 | 4.2 | 4.3 | 4.4 | 4.1 | 5.6 | 14.2 | gave up | gave up |
| One connection goes quiet and stays quiet | 4.5 | 5.0 | 5.4 | 7.3 | 45.2 | 4.8 | 4.6 | 16.9 | gave up | 10.5 | 4.3 | 4.1 | 4.2 | 4.1 |
| The server refuses more than 3 connections | 4.1 | 4.2 | 4.1 | 8.2 | 4.5 | 4.5 | 4.1 | 6.0 | 4.2 | 5.1 | 4.5 | 4.1 | 4.2 | 4.1 |
| The server cannot resume | 4.1 | 4.2 | 4.2 | 4.2 | 4.1 | 4.4 | 4.1 | 4.3 | 4.2 | 4.4 | 4.3 | 4.1 | 4.2 | 4.1 |
| The file is replaced while downloading | 7.6 | 8.3 | 4.1 | 6.4 | 4.1 | gave up | 4.2 | 4.3 | 4.6 | 4.1 | 4.3 | 4.1 | 4.2 | 4.1 |
| An older file with the same name is already there | 4.3 | 4.2 | 4.1 | 4.2 | gave up | 4.6 | WRONG FILE | 4.3 | 4.4 | WRONG FILE | 4.3 | WRONG FILE | 4.2 | WRONG FILE |
| The file arrives damaged, and a checksum is published beside it | 4.3 | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE |

Middle result of 5 rounds; bold is the best, or within 3% of it. These are simulated lines on a GitHub server. [The rules](docs/BENCHMARK.md) were written before the first run, and [every single result](bench/v1.json) is public.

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

`superfetcher mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server. Its tools run the same commands you do: download a file and wait for it, add to the list, pause, resume and remove, change settings, see the devices nearby, and send them files or text:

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
- No links for people who are far away yet: sending works on the same network. No iPhone app yet, and no videos in the Android app.
- Torrents are shared while they download and stop when done; it does not keep seeding.
- The browser button is not in the browser stores yet, so it is loaded by hand once.
- Young software: version 0.2.0.

## Contributing

Bug reports with a link that fails are the most useful thing you can send. [DEVELOPING.md](DEVELOPING.md) explains the code.

MIT licensed. The [Inter](https://rsms.me/inter/) font is under the SIL Open Font License.
