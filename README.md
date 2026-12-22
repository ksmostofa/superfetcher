<img src="site/deliver.svg" width="260" align="right" alt="A spotted dog bringing back a red frisbee">

# Superfetcher

**Fetches fast. Fetches less.**

A downloader for people and AI agents. It checks every file it can, survives bad connections, and when you update something, it fetches only what changed.

```sh
curl -fsSL https://superfetcher.pages.dev/install | sh
```

Linux and Mac. For Windows, take the zip from [Releases](https://github.com/ksmostofa/superfetcher/releases/latest). With Rust: `cargo install --git https://github.com/ksmostofa/superfetcher`.

```sh
superfetcher https://example.com/big.zip     # download, or resume, one file
superfetcher app                             # open the app
superfetcher mcp                             # give an AI agent a download tool
```

![The app](docs/app.png)

## What it does

- **Fetches only the difference.** For ZIP-based files (`.zip`, `.whl`, `.jar`, `.apk` and others) it finds the parts an older version on your disk already has. [How that works](#how-updates-work).
- **Checks what it gets.** It looks up SHA-256 checksums from GitHub, PyPI, Hugging Face, response headers and checksum files. A wrong file is never kept.
- **Doesn't give up.** It resumes after a crash or lost Wi-Fi, replaces connections that stall, and backs off when a server is busy. Expired link? Paste the new one and it continues.
- **Needs no settings.** It measures how many connections help and uses that many.
- **Never half a file.** A file appears under its name only when it is complete.
- **Asks for nothing.** No account, no tracking. The app runs on your computer and listens only there.

## Speed

No downloader wins on every line. What counts is not having a bad one: at its worst, Superfetcher takes 1.5 times as long as the fastest. The next best, Hydra, takes 3.1 times as long.

| Line | Superfetcher | curl | aria2 | Hydra | Surge |
|---|---:|---:|---:|---:|---:|
| Home line: 40 Mbit/s, 40 ms | 8.7 | **8.6** | 9.0 | 8.8 | 9.4 |
| Bad Wi-Fi: same with 1% loss | 9.7 | 75.7 | **9.6** | 18.8 | 14.7 |
| Slow server: server allows 300 KB/s per connection | **5.4** | 66.9 | 7.2 | 16.9 | 17.2 |
| Broken links: every 4th connection crawls at 20 KB/s | 9.3 | **8.6** | 52.0 | 12.5 | 27.7 |
| Fast and far: no limit, 100 ms, 600 MB | 7.5 | 15.5 | 9.0 | **5.2** | 7.3 |

Middle result of 5 rounds, in seconds. Bold is the best, or within 1% of it. Every file is checked afterwards. These are simulated lines on a GitHub server, and [the runs are public](https://github.com/ksmostofa/superfetcher/actions/workflows/benchmark.yml): fork the project and press *Run workflow* to repeat them.

On a first download no program can beat your line, so expect good downloaders to be close to each other. Updates are where it differs:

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
- No torrents, no video sites, no browser button yet.
- HTTP and HTTPS only.
- Young software: version 0.1.0.

## Contributing

Bug reports with a link that fails are the most useful thing you can send. [DEVELOPING.md](DEVELOPING.md) explains the code.

MIT licensed. The [Inter](https://rsms.me/inter/) font is under the SIL Open Font License.
