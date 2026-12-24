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
superfetcher look https://youtu.be/...       # which sizes, sound and photos a page has
superfetcher --audio https://youtu.be/...    # only the sound of a video
superfetcher play https://youtu.be/...       # watch it while it downloads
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

- **Takes any link.** Files, magnet links, `.torrent` and Metalink files need nothing else; FTP uses the curl your system has.
- **Videos and photos from almost any site.** Paste a link from YouTube, X, Instagram, TikTok, Facebook, Pinterest, LinkedIn or thousands of others, and choose: the size, only the sound, the photos. No ads, no website in between: your own computer or phone asks the site. It finds them with [yt-dlp](https://github.com/yt-dlp/yt-dlp) and [gallery-dl](https://github.com/mikf/gallery-dl), which it fetches the first time and keeps fresh, and does the downloading itself. Where a site turns strangers away, it looks in the public player that YouTube, Vimeo and Reddit make for other pages, and on a site that no tool knows it takes the video the page itself names. Some posts are only for people who are logged in; it can use your own login from your browser if you say so.
- **Watch while it comes.** Press play on a video, a song or a torrent that is still downloading, and jump anywhere in it. In the app, or in mpv, VLC and others.
- **Every browser.** [A button](#the-browser-button) sends any link, or takes over downloads over 10 MB, including from sites you are logged in to. The browser's own download is cancelled only after Superfetcher has accepted it. In Safari and others, [a bookmark](https://superfetcher.pages.dev/#get) sends the page you are on.
- **Only what you want.** Pick files from a torrent, even while it runs. Choose a video's quality, its subtitles, or just the sound.
- **Out of your way.** A queue you can reorder, a speed limit you can change at any time, downloads at night, and proxies.
- **Your phone too.** On Android, share any link to the app. Or, on any phone, turn on *Use on your phone* on your computer, scan the code, and add links or save finished files over your own Wi-Fi.
- **Sends to the next room.** Files, folders and text, to any device with Superfetcher or [LocalSend](https://localsend.org) open on the same network. It also speaks Quick Share, which Android has built in: this computer shows up in the phone's own share menu. (Checked against rquickshare, not yet with a real phone.) A phone with neither scans a code and uses its browser. Between two Superfetchers a broken transfer goes on where it stopped, even after a crash.
- **Sends to anyone, with a link.** It opens in any browser, with nothing installed, while your app is open. The files go from your computer through [a small relay](link/) that keeps nothing and cannot read them: the key is in the part of the link that browsers never send. No account. Safari and private windows keep the whole file in memory first, so very large files are better in Chrome, Firefox or Superfetcher. The free relay we run has a daily limit for everybody together, and you can run your own.
- **Every file of a page, and what comes next.** `--grab` takes all files a page links to. `follow` watches a podcast, a torrent feed, a channel or a page, and gets what is new.
- **A whole website, for reading offline.** The app offers it for any page, or use `--site`. It saves every page below an address, with its pictures and styles, and the links between them lead to the saved copies. It respects what the site asks robots to leave alone.
- **Rules for each site.** A site or a kind of file gets its own folder, speed, hours, quality, or place in the line. In the settings, or `superfetcher rule example.com at-once 1` and `rule '*.iso' hours 'sat,sun 01:00-06:00'`.
- **An icon near the clock.** It shows how much is going on, and pauses or resumes everything with one click. The window can stay closed.
- **Streams.** Saves HLS streams by itself, also live ones until they end.
- **Copy a link, get the file.** If you turn it on, links to files and torrents are downloaded as you copy them. Anything else you copy is ignored.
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

Ten lines, ten everyday troubles, 14 downloaders. Superfetcher scores 95 of 100, the next best, IDM, 87. On a clean line everyone is close, because the line is the limit. The difference is the bad days.

| | Tool | Overall | Speed | Reliability | Data | Manners |
|---:|---|---:|---:|---:|---:|---:|
| 1 | Superfetcher | **95** | 82 | 100 | 99 | 97 |
| 2 | IDM | **87** | 66 | 90 | 96 | 97 |
| 3 | Hydra | **87** | 59 | 90 | 99 | 99 |
| 4 | FluxDown | **87** | 61 | 90 | 97 | 98 |
| 5 | MDM | **86** | 71 | 82 | 98 | 94 |
| 6 | axel | **86** | 74 | 80 | 98 | 93 |
| 7 | Aria2 Next | **86** | 72 | 80 | 98 | 93 |
| 8 | Gopeed | **85** | 57 | 90 | 98 | 95 |
| 9 | Surge | **84** | 49 | 90 | 99 | 97 |
| 10 | aria2 | **84** | 62 | 80 | 99 | 94 |
| 11 | FDM | **84** | 63 | 80 | 96 | 96 |
| 12 | wget | **82** | 47 | 80 | 100 | 100 |
| 13 | Chrome | **81** | 45 | 80 | 99 | 100 |
| 14 | curl | **79** | 48 | 70 | 99 | 100 |

**Seconds for an app (ten seconds of the line)**

| Line | Limit | Superfetcher | IDM | Hydra | FluxDown | MDM | axel | Aria2 Next | Gopeed | Surge | aria2 | FDM | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Phone, 4G | 10.64 | **11.24** | 11.47 | 17.49 | 11.36 | **11.07** | **10.94** | **11.17** | 12.03 | 18.46 | 12.33 | 11.71 | 66.25 | 66.22 | 73.17 |
| Cable | 10.53 | **10.60** | 11.12 | **10.68** | **10.83** | **10.77** | **10.68** | **10.72** | 11.06 | 11.09 | **10.79** | 10.97 | **10.60** | **10.71** | **10.61** |
| Fibre | 10.49 | **10.52** | 11.65 | **10.63** | **10.74** | **10.71** | **10.67** | **10.60** | 10.89 | 12.05 | 11.82 | **10.78** | **10.53** | 11.96 | **10.54** |
| Slow DSL | 10.56 | **10.68** | **10.79** | 10.88 | **10.80** | 10.89 | **10.71** | 11.39 | 11.00 | 10.88 | **10.75** | **10.85** | **10.55** | **10.60** | **10.56** |
| Host with 4 connections at most | 10.53 | **10.59** | 10.99 | **10.71** | 16.52 | **10.84** | 11.09 | **10.70** | 16.51 | 11.34 | **10.79** | 11.03 | **10.60** | **10.68** | **10.61** |
| Busy cafe Wi-Fi | 10.61 | **11.03** | 11.79 | 18.82 | 11.72 | **11.02** | **11.04** | **11.21** | 11.87 | 26.50 | 12.30 | 11.90 | 68.49 | 74.75 | 72.35 |
| Another continent | 11.12 | **13.56** | 17.67 | 50.08 | 15.73 | 16.19 | 16.88 | 16.58 | 20.52 | 28.48 | 17.95 | 21.28 | failed | failed | failed |
| Satellite, high orbit | 12.26 | **19.26** | 23.87 | 24.24 | 26.18 | 22.06 | 24.62 | 22.26 | 23.29 | 30.61 | 25.12 | 31.24 | 23.06 | 23.10 | 23.06 |
| Satellite, low orbit | 10.59 | **11.93** | 19.68 | 65.13 | 17.63 | 17.71 | 17.34 | 17.53 | 19.03 | 29.46 | 19.88 | 17.82 | failed | failed | failed |
| Host with 1 MB/s per connection | 10.53 | **10.66** | 12.85 | 31.39 | 12.80 | **10.80** | **10.68** | **10.69** | 11.11 | 12.35 | 11.63 | 11.27 | 125.07 | 125.22 | 125.06 |

**Seconds for a document (2 MB)**

| Line | Limit | Superfetcher | IDM | Hydra | FluxDown | MDM | axel | Aria2 Next | Gopeed | Surge | aria2 | FDM | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Phone, 4G | 0.85 | 1.34 | 1.29 | **1.21** | 2.46 | 1.34 | **1.23** | 1.42 | 1.97 | 4.18 | 1.66 | 1.47 | 3.23 | 2.27 | 1.86 |
| Cable | 0.24 | **0.27** | 0.43 | 0.36 | 0.38 | 0.42 | 0.29 | 0.33 | 0.70 | 0.59 | 0.48 | 0.48 | 0.32 | 0.37 | 0.32 |
| Fibre | 0.06 | **0.09** | 0.19 | 0.14 | 0.17 | 0.22 | 0.15 | 0.11 | 0.39 | 0.30 | 0.14 | 0.20 | 0.11 | 0.18 | 0.11 |
| Slow DSL | 2.89 | 3.05 | 3.08 | 3.02 | **2.94** | 3.27 | 3.07 | 3.24 | 3.22 | 3.12 | **2.95** | 3.07 | **2.89** | **2.95** | **2.89** |
| Host with 4 connections at most | 0.24 | 0.34 | 0.45 | 0.35 | 0.35 | 0.52 | 0.79 | **0.32** | 0.65 | 0.59 | 0.48 | 0.50 | **0.32** | 0.35 | **0.32** |
| Busy cafe Wi-Fi | 1.82 | **2.15** | 2.51 | 2.75 | 11.47 | 2.29 | 2.38 | 2.85 | 4.97 | 11.73 | 5.51 | 3.34 | 10.79 | 10.88 | 9.64 |
| Another continent | 0.83 | **1.57** | 3.16 | 2.27 | 2.09 | 1.80 | 1.63 | 1.70 | 3.70 | 3.18 | 2.98 | 3.40 | 2.00 | 2.11 | 2.90 |
| Satellite, high orbit | 2.22 | **3.79** | 7.29 | 7.94 | 5.48 | 4.48 | 4.40 | 4.71 | 9.84 | 8.07 | 7.45 | 8.45 | 5.45 | 5.47 | 5.45 |
| Satellite, low orbit | 0.30 | **0.53** | 0.85 | 0.74 | 2.45 | 0.81 | 0.77 | 0.98 | 1.22 | 3.66 | 1.48 | 1.21 | 3.07 | 1.86 | 3.34 |
| Host with 1 MB/s per connection | 0.24 | 0.30 | 0.78 | 0.66 | 2.15 | 0.40 | **0.28** | 0.74 | 1.34 | 2.34 | 1.12 | 0.66 | 2.08 | 2.16 | 2.08 |

**Trouble: seconds until the right file**

| What happens | Superfetcher | IDM | Hydra | FluxDown | MDM | axel | Aria2 Next | Gopeed | Surge | aria2 | FDM | wget | Chrome | curl |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Nothing goes wrong | 4.2 | 4.3 | 4.1 | 4.3 | 4.3 | 4.1 | 4.2 | 4.4 | 4.3 | 4.1 | 4.5 | 4.2 | 4.3 | 4.2 |
| The computer loses power halfway | 4.7 | 6.7 | 6.5 | 6.7 | 6.0 | 6.5 | 6.5 | 7.1 | 6.7 | 6.4 | 4.1 | 4.5 | 6.9 | 4.5 |
| Wi-Fi drops out for 6 seconds | 9.9 | 8.3 | 8.6 | 9.5 | 9.0 | 7.9 | 8.2 | 8.1 | 10.6 | 10.3 | 9.4 | 10.2 | 15.4 | 11.8 |
| The server hangs up every 1.5 MB | 4.2 | 4.4 | 4.4 | 4.8 | 4.3 | 4.1 | 4.2 | 4.4 | 5.6 | 4.1 | 4.5 | 14.3 | gave up | gave up |
| One connection goes quiet and stays quiet | 4.8 | 5.2 | 5.4 | 7.3 | 4.8 | 45.4 | 4.6 | 16.9 | 4.3 | 10.6 | gave up | 4.2 | 4.4 | 4.2 |
| The server refuses more than 3 connections | 4.1 | 4.3 | 4.2 | 8.3 | 4.8 | 4.6 | 4.1 | 6.0 | 4.5 | 5.1 | 4.2 | 4.2 | 4.3 | 4.1 |
| The server cannot resume | 4.2 | 4.2 | 4.2 | 4.3 | 4.6 | 4.2 | 4.2 | 4.4 | 4.3 | 4.4 | 4.2 | 4.1 | 4.4 | 4.1 |
| The file is replaced while downloading | 6.7 | 8.4 | 4.1 | 6.4 | gave up | 4.1 | 4.2 | 4.4 | 4.3 | 4.1 | 4.7 | 4.2 | 4.3 | 4.1 |
| An older file with the same name is already there | 4.2 | 4.3 | 4.1 | 4.2 | 4.7 | gave up | WRONG FILE | 4.4 | 4.3 | WRONG FILE | 4.4 | WRONG FILE | 4.3 | WRONG FILE |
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
- A link works only while the computer that shares it is on. No iPhone app yet.
- Sites change often, and some posts need a login. Not everything can be found. Films with copy protection (Netflix and such) do not work.
- Torrents stop sharing when they are done, unless you turn on *Keep sharing torrents afterwards*. That works for whole torrents, not for a choice of files, and it does not open ports on your router, so it reaches fewer people.
- The browser button is not in the browser stores yet, so it is loaded by hand once.
- Young software: version 0.3.0.

## Contributing

Bug reports with a link that fails are the most useful thing you can send. [DEVELOPING.md](DEVELOPING.md) explains the code.

MIT licensed. The [Inter](https://rsms.me/inter/) font is under the SIL Open Font License.
