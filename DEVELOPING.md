# How the code fits together

| File | Job |
|---|---|
| `main.rs` | Options, and one download from start to finish |
| `fetch.rs` | Connections: how many, who fetches what, failures, speed limit |
| `net.rs` | HTTP requests, redirects, published checksums |
| `zip.rs` | Finds what an old and a new ZIP have in common |
| `index.rs` | Remembers finished downloads |
| `app.rs` | The queue and the local web page in `ui/` |
| `mcp.rs` | The agent server |
| `ui.rs` | Progress in the terminal, logs and JSON |

Rules worth keeping:

- A file appears under its real name only when complete and, if a checksum is known, correct.
- Reuse is a guess until the published checksum of the whole file proves it.
- One connection's failure never slows another.
- Every bug found in the wild becomes a test in `tests/hostile.rs`.
- The look is defined in `ui/tokens.css` and `ui/themes.json`. `ui/check-contrast.py` must pass.
