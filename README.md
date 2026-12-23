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
superfetcher link holiday.mp4                # a link that opens in any browser, anywhere
superfetcher follow https://example.com/feed # get whatever is new from now on
superfetcher --grab --only "*.pdf" https://example.com/papers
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
- **Sends to anyone, with a link.** It opens in any browser, with nothing installed, while your app is open. The files go from your computer through [a small relay](link/) that keeps nothing and cannot read them: the key is in the part of the link that browsers never send. No account. Safari and private windows keep the whole file in memory first, so very large files are better in Chrome, Firefox or Superfetcher. The free relay we run has a daily limit for everybody together, and you can run your own.
- **Every file of a page, and what comes next.** `--grab` takes all files a page links to. `follow` watches a podcast, a torrent feed, a channel or a page, and gets what is new.
- **Streams.** Saves HLS streams by itself, also live ones until they end.
- **Tidy, if you like.** A folder for each kind of file, archives unpacked, and sleep or shut down when everything is done.
- **Speaks 19 languages.** Translated by a machine: corrections are welcome.
- **Fits what you use.** Programs and buttons made for aria2 work with it after `superfetcher set aria2 on`.
- **Fetches only the difference.** For ZIP-based files (`.zip`, `.whl`, `.jar`, `.apk` and others) it finds the parts an older version on your disk already has. [How that works](#how-updates-work).
- **Checks what it gets.** It looks up SHA-256 checksums from GitHub, PyPI, Hugging Face, response headers and checksum files. A wrong file is never kept.
- **Doesn't give up.** It resumes after a crash or lost Wi-Fi, replaces connections that stall, and backs off when a server is busy. Expired link? Paste the new one and it continues.
- **Needs no settings.** It measures how many connections help and uses that many.
- **Never half a file.** A file appears under its name only when it is complete.
- **Asks for nothing.** No account, no tracking. The app runs on your computer and listens only there, unless you turn on phone access.

[Who does what](docs/COMPARE.md): a list next to IDM, FDM, Rayburst, MDM, JDownloader, LocalSend and Feem, also of what they have and we don't.

## Speed

Ten lines, ten everyday troubles, 14 downloaders. Superfetcher scores 94 of 100, the next best, MDM, 88. On a clean line everyone is close, because the line is the limit. The difference is the bad days.

| | Tool | Overall | Speed | Reliability | Data | Manners |
|---:|---|---:|---:|---:|---:|---:|
| 1 | Superfetcher | **94** | 81 | 100 | 99 | 97 |
| 2 | MDM | **88** | 70 | 88 | 98 | 94 |
| 3 | Hydra | **87** | 59 | 90 | 99 | 99 |
| 4 | IDM | **87** | 66 | 88 | 96 | 96 |
| 5 | axel | **87** | 74 | 80 | 98 | 94 |
| 6 | FluxDown | **86** | 60 | 90 | 97 | 98 |
| 7 | Aria2 Next | **85** | 71 | 80 | 98 | 94 |
| 8 | Gopeed | **85** | 57 | 90 | 98 | 95 |
| 9 | Surge | **84** | 48 | 90 | 99 | 97 |
| 10 | FDM | **83** | 63 | 80 | 95 | 95 |
| 11 | aria2 | **83** | 60 | 80 | 99 | 95 |
| 12 | wget | **82** | 47 | 80 | 100 | 100 |
| 13 | Chrome | **80** | 43 | 80 | 99 | 100 |
| 14 | curl | **79** | 47 | 70 | 99 | 100 |

**Seconds for an app (ten seconds of the line)**

| Line | Limit | Superfetcher | MDM | Hydra | IDM | axel | FluxDown | Aria2 Next | Gopeed | Surge | FDM | aria2 | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Phone, 4G | 10.64 | **11.06** | **11.09** | 16.70 | 11.60 | **11.07** | **11.24** | **11.03** | 12.03 | 16.22 | 11.60 | 11.98 | 70.58 | 69.87 | 66.63 |
| Cable | 10.53 | **10.71** | **10.81** | **10.73** | 11.15 | **10.69** | 10.95 | **10.72** | 11.04 | 11.60 | 11.27 | 11.51 | **10.61** | 11.17 | **10.61** |
| Fibre | 10.49 | 11.58 | 11.21 | **10.75** | 11.86 | **10.67** | 10.91 | **10.63** | **10.83** | 13.31 | 11.17 | 13.57 | **10.53** | 13.61 | **10.54** |
| Slow DSL | 10.56 | **10.71** | **10.80** | **10.77** | **10.80** | **10.67** | **10.72** | 11.18 | 10.94 | 10.89 | **10.80** | **10.71** | **10.55** | **10.58** | **10.55** |
| Host with 4 connections at most | 10.53 | **10.80** | 11.06 | **10.84** | 11.25 | 11.09 | 16.51 | **10.75** | 14.36 | 11.84 | 11.19 | 11.49 | **10.61** | 11.45 | **10.61** |
| Busy cafe Wi-Fi | 10.61 | 11.76 | **11.03** | 18.93 | 11.66 | **11.26** | 11.62 | **11.29** | 12.33 | 29.50 | 11.74 | 12.06 | 70.83 | 71.26 | 75.60 |
| Another continent | 11.12 | **14.00** | 16.12 | 50.36 | 17.54 | 18.28 | 15.40 | 16.54 | 21.36 | 27.47 | 19.79 | 17.91 | failed | failed | failed |
| Satellite, high orbit | 12.26 | **18.51** | 24.91 | 22.66 | 24.25 | 24.18 | 26.93 | 22.72 | 23.02 | 29.61 | 29.65 | 22.47 | 23.06 | 23.41 | 23.06 |
| Satellite, low orbit | 10.59 | **12.22** | 17.44 | 64.34 | 17.99 | 17.39 | 18.95 | 17.05 | 19.19 | 28.96 | 18.16 | 18.80 | failed | failed | failed |
| Host with 1 MB/s per connection | 10.53 | **10.76** | **10.74** | 31.40 | 12.63 | **10.67** | 12.80 | **10.66** | 11.05 | 12.35 | 11.26 | 11.59 | 125.06 | 125.24 | 125.08 |

**Seconds for a document (2 MB)**

| Line | Limit | Superfetcher | MDM | Hydra | IDM | axel | FluxDown | Aria2 Next | Gopeed | Surge | FDM | aria2 | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Phone, 4G | 0.85 | 1.38 | 1.33 | **1.24** | 1.34 | **1.26** | 3.48 | 1.54 | 2.03 | 4.19 | 1.50 | 2.88 | 3.89 | 4.71 | 3.07 |
| Cable | 0.24 | **0.26** | 0.40 | 0.36 | 0.43 | 0.28 | 0.37 | 0.33 | 0.66 | 0.59 | 0.51 | 0.48 | 0.32 | 0.38 | 0.32 |
| Fibre | 0.06 | **0.09** | 0.29 | 0.14 | 0.16 | 0.15 | 0.17 | 0.22 | 0.35 | 0.30 | 0.32 | 0.21 | 0.11 | 0.19 | 0.11 |
| Slow DSL | 2.89 | 2.98 | 3.20 | 3.03 | 3.04 | 3.06 | **2.92** | 3.19 | 3.16 | 3.12 | 3.07 | **2.95** | **2.88** | **2.91** | **2.89** |
| Host with 4 connections at most | 0.24 | 0.34 | 0.58 | 0.36 | 0.42 | 0.77 | 0.38 | 0.33 | 0.66 | 0.59 | 0.53 | 0.52 | **0.32** | 0.47 | **0.32** |
| Busy cafe Wi-Fi | 1.82 | **2.27** | 2.34 | 3.00 | 2.38 | **2.24** | 10.21 | 2.51 | 4.58 | 11.94 | 2.93 | 5.15 | 8.61 | 10.38 | 12.25 |
| Another continent | 0.83 | **1.40** | 1.94 | 2.27 | 3.17 | 1.80 | 3.17 | 1.91 | 3.77 | 3.18 | 3.19 | 2.70 | 2.24 | 2.10 | 2.88 |
| Satellite, high orbit | 2.22 | **3.79** | 4.52 | 6.07 | 8.53 | 4.40 | 5.51 | 4.71 | 9.89 | 8.08 | 8.45 | 7.47 | 5.45 | 5.49 | 5.45 |
| Satellite, low orbit | 0.30 | 0.74 | 0.68 | 0.90 | 0.93 | **0.61** | 2.60 | 0.96 | 1.71 | 3.41 | 1.02 | 1.46 | 2.33 | 1.19 | 2.27 |
| Host with 1 MB/s per connection | 0.24 | 0.30 | 0.39 | 0.66 | 0.78 | **0.28** | 2.14 | 0.73 | 1.34 | 2.35 | 0.66 | 1.10 | 2.07 | 2.14 | 2.08 |

**Trouble: seconds until the right file**

| What happens | Superfetcher | MDM | Hydra | IDM | axel | FluxDown | Aria2 Next | Gopeed | Surge | FDM | aria2 | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Nothing goes wrong | 4.2 | 4.2 | 4.1 | 4.2 | 4.1 | 4.2 | 4.2 | 4.3 | 4.3 | 4.4 | 4.1 | 4.1 | 4.2 | 4.1 |
| The computer loses power halfway | 4.7 | 5.8 | 6.4 | WRONG FILE | 6.5 | 6.6 | 6.5 | 6.8 | 6.7 | 3.9 | 6.4 | 4.4 | 6.6 | 4.4 |
| Wi-Fi drops out for 6 seconds | 9.9 | 9.0 | 8.5 | 8.3 | 7.9 | 9.4 | 8.2 | 8.0 | 10.5 | 9.4 | 10.2 | 10.1 | 15.1 | 11.8 |
| The server hangs up every 1.5 MB | 4.2 | 4.2 | 4.4 | 4.3 | 4.1 | 4.8 | 4.2 | 4.3 | 5.5 | 4.4 | 4.1 | 14.2 | gave up | gave up |
| One connection goes quiet and stays quiet | 4.9 | 4.8 | 5.4 | 5.0 | 44.6 | 7.3 | 4.6 | 16.9 | 4.3 | gave up | 10.5 | 4.1 | 4.2 | 4.1 |
| The server refuses more than 3 connections | 4.1 | 4.5 | 4.1 | 4.2 | 4.4 | 8.2 | 4.1 | 5.6 | 4.5 | 4.2 | 5.1 | 4.1 | 4.2 | 4.1 |
| The server cannot resume | 4.1 | 4.5 | 4.2 | 4.2 | 4.1 | 4.2 | 4.1 | 4.3 | 4.3 | 4.2 | 4.4 | 4.1 | 4.2 | 4.1 |
| The file is replaced while downloading | 6.7 | gave up | 4.1 | 8.3 | 4.1 | 6.3 | 4.2 | 4.3 | 4.3 | 4.6 | 4.1 | 4.1 | 4.2 | 4.1 |
| An older file with the same name is already there | 4.2 | 4.6 | 4.1 | 4.2 | gave up | 4.2 | WRONG FILE | 4.3 | 4.3 | 4.4 | WRONG FILE | WRONG FILE | 4.2 | WRONG FILE |
| The file arrives damaged, and a checksum is published beside it | 4.2 | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE | WRONG FILE |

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
- A link works only while the computer that shares it is on. No iPhone app yet, and no videos in the Android app.
- Torrents are shared while they download and stop when done; it does not keep seeding.
- The browser button is not in the browser stores yet, so it is loaded by hand once.
- Young software: version 0.3.0.

## Contributing

Bug reports with a link that fails are the most useful thing you can send. [DEVELOPING.md](DEVELOPING.md) explains the code.

MIT licensed. The [Inter](https://rsms.me/inter/) font is under the SIL Open Font License.
