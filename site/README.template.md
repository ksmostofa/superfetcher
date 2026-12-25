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
- **Sends to the next room.** Files, folders and text, to any device with Superfetcher or [LocalSend](https://localsend.org) open on the same network. It also speaks Quick Share, which Android has built in: this computer shows up in the phone's own share menu. (Checked against rquickshare, not yet with a real phone.) With [Tailscale](https://tailscale.com) your own devices find each other from anywhere, not only on the same Wi-Fi. A phone with neither scans a code and uses its browser. Between two Superfetchers a broken transfer goes on where it stopped, even after a crash.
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

@VERDICT@

@RACE@

Middle result of @ROUNDS@ rounds; bold is the best, or within 3% of it. These are simulated lines on a GitHub server. [The rules](docs/BENCHMARK.md) were written before the first run, and [every single result](bench/v1.json) is public.

**Check it on your own network:** open Race in the app, or run `superfetcher race`. It races every downloader it finds on your computer, with the same real files, in random order. To repeat the table above, fork the project and press *Run workflow*.

On a clean line no program can beat the line, so good downloaders are close to each other. Updates are where it differs:

@UPDATES@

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
- Young software: version @VERSION@.

## Contributing

Bug reports with a link that fails are the most useful thing you can send. [DEVELOPING.md](DEVELOPING.md) explains the code.

MIT licensed. The [Inter](https://rsms.me/inter/) font is under the SIL Open Font License.
