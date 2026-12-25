# Who does what

Superfetcher next to the programs people use for downloading and sending. From their own pages, manuals and releases, and from our tests, on 25 December 2026. **?** means we did not find it, not that it is missing. Something wrong? [Tell us](https://github.com/ksmostofa/superfetcher/issues) and we fix it.

Speed is on [another page](../README.md#speed), measured.

## Downloading

| | Superfetcher | IDM | FDM | Rayburst (was Motrix Next) | MDM | JDownloader |
|---|---|---|---|---|---|---|
| Price | free | paid after 30 days | free | free | free | free |
| Open source | yes | no | no | yes | yes | mostly |
| Computers | Windows, Mac, Linux, FreeBSD | Windows | Windows, Mac, Linux | Windows, Mac, Linux | Windows, Mac, Linux | Windows, Mac, Linux, with Java |
| Phones | Android | no | Android | no | Android | no |
| Installer for Windows | 5 MB | 13 MB | 54 MB | 23 to 104 MB for all systems | 38 MB, with ffmpeg | ? |
| Many connections, resuming | yes | yes | yes | yes | yes | yes |
| Finds a published checksum and checks the file by itself | yes | no, tested | no, tested | no, engine tested | no, tested | ? |
| Fetches only what changed in an update | yes, ZIP-based files | ? | ? | ? | ? | ? |
| Torrents and magnet links | yes | no | yes | yes | yes | no |
| Videos from sites | yes, gets yt-dlp by itself | yes | with add-ons | ? | yes, with yt-dlp | yes |
| Streams (HLS), and recording live ones | yes, built in | ? | ? | yes | yes | ? |
| Paste a link, choose size, sound or photos | yes, on Android too | sizes, from the browser | sizes, with add-ons | ? | ? | yes |
| Photos of posts (X, Instagram, Pinterest...) | yes, gets gallery-dl by itself | ? | ? | ? | ? | yes |
| Plays while it downloads | yes, in the app or any player | ? | ? | ? | yes | no |
| Every file of a page | yes | yes | ? | ? | yes | yes |
| Follows feeds | podcasts, torrents, channels, any page | ? | ? | ? | torrents | ? |
| A folder for each kind of file | yes | yes | ? | yes | yes | yes |
| Gets some files out of a ZIP without the rest | yes | ? | ? | ? | yes | ? |
| Unpacks archives | yes | ? | ? | ? | ? | yes |
| Downloads only at certain hours | any hours and days | any schedule | any schedule | any schedule for speeds | any schedule | yes |
| Sleep or shut down when done | yes | yes | yes | yes | yes | with an add-on |
| Changing the order of what waits | yes | yes | ? | ? | yes | ? |
| Takes links as you copy them | yes, links to files | yes | ? | ? | ? | yes |
| Keeps sharing torrents, up to a limit | yes, whole torrents | no torrents | ? | ? | yes | no torrents |
| Browser button | yes, not in the stores yet | yes | yes | yes | yes | yes |
| Command line | everything | starting downloads | no | ? | yes | yes |
| For AI agents (MCP) | everything | ? | ? | ? | yes | ? |
| Works with programs made for aria2 | yes | no | no | its engine does | yes | no |
| Races every downloader on your own line | yes | no | no | no | no | no |
| Languages | 19 (the race and error messages are in English) | 40 | ? | 27 | 87 | ? |

## Sending

| | Superfetcher | LocalSend | Feem | Quick Share |
|---|---|---|---|---|
| Price, open source | free, yes | free, yes | free to download, ? | free, no |
| Devices | Windows, Mac, Linux, Android | the same and iPhone | the same and iPhone | Android, Windows |
| Sends to LocalSend | yes | yes | no | no |
| Sends to Android's own Quick Share | yes, tested with another program that speaks it, not yet with a phone | no | no | yes |
| To a device with nothing installed, on the same Wi-Fi | yes, scan a code | yes, a link | ? | from a phone, with a code |
| Finds your own devices through Tailscale, away from home | yes | no, you type the address | ? | no |
| Goes on where it stopped, even after a crash | between two Superfetchers | no | yes | ? |
| 1 GB between two programs on one computer | 0.5 s | 3.7 s | not measured | not measured |
| 1000 small files over Wi-Fi | 1.1 s | over 11 s | not measured | not measured |
| Installer | 5 MB, Android 16 MB | 24 to 61 MB | ? | part of Android |

## What others have and we don't

- An iPhone app: LocalSend and Feem. With us an iPhone scans a code and uses its browser.
- ED2K links: Rayburst and Gopeed.
- Queues with names and a window of their own: IDM and MDM. We have rules for each site or kind of file instead. Add-ons: FDM and Gopeed.
- Paid "debrid" accounts and solving captchas on file hosts: JDownloader and MDM, in part. We are not planning it.
- Themes that look like Windows 7, screen reader tests: MDM.
- Being in the app stores and the browser stores. We are not there yet.
- Our window is a page in your own browser, which is why the program is so small. The first video or photo page fetches yt-dlp or gallery-dl, free programs that know the sites.
