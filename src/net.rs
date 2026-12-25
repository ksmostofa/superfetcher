//! HTTP plumbing: redirects we can inspect, exact ranges, published checksums.
use crate::{ahead::Ahead, util::*};
use std::{io::Read, time::Duration};
use ureq::{Agent, Body, http::Response};

/// Asked for when the reply should be a list of checksums.
const SUMS: &str = "text/plain, */*;q=0.1";

pub struct Net {
    agent: Agent,
    headers: Vec<(String, String)>,
    /// The hosts the user named; only they get the headers.
    hosts: Vec<String>,
}

/// Where a URL really leads, and what the server said about the file.
pub struct Opened {
    pub url: String,
    pub res: Response<Body>,
    pub sha256: Option<String>,
}

pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    let rest = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    rest.rsplit_once('@').map_or(rest, |x| x.1)
}

pub fn join(base: &str, to: &str) -> String {
    // An address of its own begins with a scheme; one inside a question does not count.
    if to.split_once("://").is_some_and(|x| !x.0.is_empty() && x.0.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))) {
        return to.into();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    if let Some(r) = to.strip_prefix("//") {
        return format!("{scheme}://{r}");
    }
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let path = rest[authority.len()..].split(['?', '#']).next().unwrap_or("");
    if to.is_empty() || to.starts_with('?') {
        return format!("{scheme}://{authority}{path}{to}");
    }
    let full = if to.starts_with('/') { to.to_string() } else { format!("{}/{to}", path.rsplit_once('/').map_or("", |x| x.0)) };
    let (path, more) = full.split_at(full.find(['?', '#']).unwrap_or(full.len()));
    // Up one folder for every "..", as browsers do it. Strict servers refuse them.
    let mut out: Vec<&str> = vec![];
    let all: Vec<&str> = path.split('/').skip(1).collect();
    for (n, s) in all.iter().enumerate() {
        match *s {
            "." | ".." => {
                if *s == ".." { out.pop(); }
                if n + 1 == all.len() { out.push("") }
            }
            s => out.push(s),
        }
    }
    format!("{scheme}://{authority}/{}{more}", out.join("/"))
}

pub fn header<'a>(r: &'a Response<Body>, name: &str) -> Option<&'a str> {
    r.headers().get(name)?.to_str().ok()
}

fn sha_header(r: &Response<Body>) -> Option<String> {
    // Hugging Face: the LFS object id is the file's SHA-256.
    if let Some(e) = header(r, "x-linked-etag").map(|e| e.trim_matches('"')).filter(|e| is_sha256(e)) {
        return Some(e.to_lowercase());
    }
    // RFC 9530 and its predecessor. With a partial reply these still describe the whole file.
    for name in ["repr-digest", "digest"] {
        for part in header(r, name).unwrap_or("").split(',') {
            if let Some((k, v)) = part.trim().split_once('=')
                && k.eq_ignore_ascii_case("sha-256")
                && let Some(b) = unbase64(v.trim_matches(':')).filter(|b| b.len() == 32)
            {
                return Some(hex(&b));
            }
        }
    }
    None
}

impl Net {
    pub fn new(headers: Vec<(String, String)>, urls: &[String]) -> Self {
        let hosts = urls.iter().map(|u| host(u).to_string()).collect();
        let config = Agent::config_builder()
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .max_idle_connections(64)
            .max_idle_connections_per_host(64)
            .user_agent(concat!("superfetcher/", env!("CARGO_PKG_VERSION")))
            .build();
        let agent = Agent::with_parts(config, Ahead::default(), ureq::unversioned::resolver::DefaultResolver::default());
        Net { agent, headers, hosts }
    }

    /// GET with redirects followed by hand. Custom headers (tokens, cookies)
    /// go only to the host the user named, never to where it redirects.
    pub fn open(&self, start: &str, range: Option<(u64, u64)>, if_range: Option<&str>) -> Result<Opened, String> {
        let (mut url, mut sha256) = (start.to_string(), None);
        for _ in 0..12 {
            let mut q = self.agent.get(&url).header("Accept-Encoding", "identity");
            if let Some((a, b)) = range {
                q = q.header("Range", format!("bytes={a}-{}", b - 1));
                if let Some(tag) = if_range {
                    q = q.header("If-Range", tag);
                }
            }
            if host(&url) == host(start) && self.hosts.iter().any(|h| h == host(&url)) {
                for (k, v) in &self.headers {
                    q = q.header(k, v);
                }
            }
            let res = q.call().map_err(|e| e.to_string())?;
            sha256 = sha256.or_else(|| sha_header(&res));
            match (res.status().as_u16(), header(&res, "location")) {
                (301 | 302 | 303 | 307 | 308, Some(to)) => {
                    let next = join(&url, to);
                    if url.starts_with("https:") && next.starts_with("http:") {
                        return Err("The server redirected from https to insecure http".into());
                    }
                    url = next;
                }
                _ => return Ok(Opened { url, res, sha256 }),
            }
        }
        Err("Too many redirects".into())
    }

    /// Something small and only nice to have, so never worth a long wait: where it was in the end, and what it is.
    pub fn small(&self, url: &str, agent: Option<&str>, limit: u64, wait: Duration) -> Option<(String, Option<Vec<u8>>)> {
        let (mut url, begun) = (url.to_string(), std::time::Instant::now());
        for _ in 0..6 {
            let mut q = self.agent.get(&url);
            if let Some(a) = agent { q = q.header("User-Agent", a) }
            if self.hosts.iter().any(|h| h == host(&url)) {
                for (k, v) in &self.headers { q = q.header(k, v) }
            }
            let mut r = q.config().timeout_global(Some(wait.checked_sub(begun.elapsed())?)).build().call().ok()?;
            if let Some(to) = header(&r, "location").filter(|_| r.status().is_redirection()) {
                let next = join(&url, to);
                if url.starts_with("https:") && !next.starts_with("https:") { return None }
                url = next;
                continue;
            }
            if r.status() != 200 { return Some((url, None)) }
            let mut b = vec![];
            r.body_mut().with_config().limit(limit).reader().read_to_end(&mut b).ok()?;
            return Some((url, Some(b)));
        }
        None
    }

    fn text(&self, url: &str, accept: &str, limit: u64) -> Option<String> {
        let mut url = url.to_string();
        for _ in 0..5 {
            let mut q = self.agent.get(&url).header("Accept", accept);
            if url.starts_with("https://api.github.com/")
                && let Some(t) = ["GITHUB_TOKEN", "GH_TOKEN"].iter().find_map(|v| std::env::var(v).ok())
            {
                q = q.header("Authorization", format!("Bearer {t}"));
            }
            let mut r = q.config().timeout_global(Some(Duration::from_secs(10))).build().call().ok()?;
            if r.status() == 200 {
                // Some sites answer every address with a page, or with something huge.
                let size = header(&r, "content-length").and_then(|l| l.parse().ok()).unwrap_or(0u64);
                if size > limit || accept == SUMS && header(&r, "content-type").is_some_and(|t| t.contains("html")) {
                    return None;
                }
                let mut body = r.body_mut().with_config().limit(limit).reader();
                let mut text = vec![];
                if accept == SUMS {
                    body.by_ref().take(64).read_to_end(&mut text).ok()?;
                    // A comment or signature header may come first; anything else is no checksum file.
                    let fits = is_sha256(&String::from_utf8_lossy(&text)) || text.starts_with(b"#") || text.starts_with(b"-----BEGIN PGP");
                    if !fits {
                        return None;
                    }
                }
                body.read_to_end(&mut text).ok()?;
                return String::from_utf8(text).ok();
            }
            let next = join(&url, header(&r, "location").filter(|_| r.status().is_redirection())?);
            if url.starts_with("https:") && !next.starts_with("https:") {
                return None; // a checksum is only as good as how it arrived
            }
            url = next;
        }
        None
    }

    /// Checksums the big hosts publish through their APIs.
    pub fn published_sha256(&self, url: &str) -> Option<String> {
        let path = url.split_once("://")?.1.split(['?', '#']).next()?;
        let p: Vec<&str> = path.split('/').collect();
        match p[..] {
            ["github.com", owner, repo, "releases", kind @ ("download" | "latest"), a, b] => {
                let (tag, name) = if kind == "latest" { ("latest".into(), b) } else { (format!("tags/{a}"), b) };
                let api = format!("https://api.github.com/repos/{owner}/{repo}/releases/{tag}");
                let v: serde_json::Value = serde_json::from_str(&self.text(&api, "application/json", 32 << 20)?).ok()?;
                let name = percent_decode(name);
                let assets = v["assets"].as_array()?;
                let digest = assets.iter().find(|x| x["name"] == name.as_str())?["digest"].as_str();
                if let Some(d) = digest.and_then(|d| d.strip_prefix("sha256:")).filter(|d| is_sha256(d)) {
                    return Some(d.to_lowercase());
                }
                // Releases from before mid-2025 have no digest, but often a checksum file.
                let mut lists: Vec<_> = assets.iter().filter(|x| {
                    let n = x["name"].as_str().unwrap_or("").to_lowercase();
                    (n.contains("sha256") || n.contains("checksum")) && x["size"].as_u64().is_some_and(|s| s < 1 << 20)
                        && ![".sig", ".asc", ".pem", ".json"].iter().any(|e| n.ends_with(e))
                }).collect();
                let own = format!("{name}.sha256");
                lists.sort_by_key(|x| x["name"] != own.as_str());
                lists.iter().take(3).find_map(|x| {
                    let text = self.text(x["browser_download_url"].as_str()?, "*/*", 1 << 20)?;
                    find_sum(&text, &name, x["name"] == own.as_str())
                })
            }
            ["files.pythonhosted.org", .., file] => {
                // name-version-tags.whl or name-version.tar.gz. The page for one version
                // is small; the one for the whole project can be megabytes.
                let file = percent_decode(file);
                let mut w = file.split('-');
                let (project, version) = (w.next()?, w.next()?.trim_end_matches(".tar.gz").trim_end_matches(".zip"));
                let api = format!("https://pypi.org/pypi/{project}/{version}/json");
                let v: serde_json::Value = serde_json::from_str(&self.text(&api, "application/json", 32 << 20)?).ok()?;
                let d = v["urls"].as_array()?.iter().find(|x| x["filename"] == file.as_str())?["digests"]["sha256"].as_str()?;
                is_sha256(d).then(|| d.to_lowercase())
            }
            _ => None,
        }
    }

    /// Checksum files people leave next to a download.
    pub fn sibling_sha256(&self, url: &str) -> Option<String> {
        let clean = url.split(['?', '#']).next()?;
        let (dir, file) = clean.rsplit_once('/')?;
        if clean != url || dir.ends_with('/') || file.is_empty() {
            return None;
        }
        let name = percent_decode(file);
        let own = self.text(&format!("{clean}.sha256"), SUMS, 1 << 16).and_then(|t| find_sum(&t, &name, true));
        own.or_else(|| {
            ["SHA256SUMS", "SHASUMS256.txt", "sha256sums.txt"]
                .iter()
                .find_map(|f| find_sum(&self.text(&format!("{dir}/{f}"), SUMS, 1 << 20)?, &name, false))
        })
    }
}

/// Finds `name` in `sha256sum` output. `alone` also accepts a bare checksum.
fn find_sum(text: &str, name: &str, alone: bool) -> Option<String> {
    text.lines().find_map(|l| {
        let mut w = l.split_whitespace();
        let sum = w.next().filter(|s| is_sha256(s))?;
        let of = w.next().map(|n| n.trim_start_matches('*').trim_start_matches("./"));
        (of == Some(name) || alone && of.is_none()).then(|| sum.to_lowercase())
    })
}

pub fn percent_decode_plus(s: &str) -> String {
    percent_decode(&s.replace('+', " "))
}

/// `bytes 0-99/1234` -> (0, 1234)
pub fn content_range(r: &Response<Body>) -> Option<(u64, u64)> {
    let (range, total) = header(r, "content-range")?.strip_prefix("bytes ")?.split_once('/')?;
    Some((range.split_once('-')?.0.parse().ok()?, total.parse().ok()?))
}

/// A strong validator, for detecting that the file changed between requests.
pub fn validator(r: &Response<Body>) -> Option<String> {
    header(r, "etag").filter(|e| e.starts_with('"')).or_else(|| header(r, "last-modified")).map(Into::into)
}

pub fn file_name(url: &str, r: &Response<Body>) -> String {
    let from_header = header(r, "content-disposition").and_then(|d| {
        let mut plain = None;
        for p in d.split(';').map(str::trim) {
            match p.split_once('=') {
                Some((k, v)) if k.eq_ignore_ascii_case("filename*") => {
                    return v.rsplit_once('\'').map(|x| percent_decode(x.1));
                }
                Some((k, v)) if k.eq_ignore_ascii_case("filename") => plain = Some(v.trim_matches('"').to_string()),
                _ => {}
            }
        }
        plain
    });
    from_header.map_or_else(|| url_name(url), |n| clean_name(&n))
}

pub fn url_name(url: &str) -> String {
    let path = url.split_once("://").map_or(url, |x| x.1).split(['?', '#']).next().unwrap_or("");
    clean_name(&percent_decode(path.split_once('/').map_or("", |x| x.1).rsplit('/').next().unwrap_or("")))
}

/// A server must never choose a directory, a hidden file, or a control character.
pub fn clean_name(s: &str) -> String {
    let s: String = s.rsplit(['/', '\\']).next().unwrap_or("").chars()
        .map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
    let s = s.trim().trim_start_matches('.').trim_end_matches('.');
    let mut end = s.len().min(200);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    if end == 0 { "download".into() } else { s[..end].into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls() {
        assert_eq!(join("https://a.b/c/d?x", "e"), "https://a.b/c/e");
        assert_eq!(join("https://a.b/c/d", "/e"), "https://a.b/e");
        assert_eq!(join("http://a.b", "//z/y"), "http://z/y");
        assert_eq!(join("https://a.b/k(1)/v/1/x.m3u8?t=/q/", "../../f(2)/v/y.ts?s=../z"), "https://a.b/k(1)/f(2)/v/y.ts?s=../z");
        assert_eq!(join("https://a.b/c/d", "../../../e/./f/.."), "https://a.b/e/");
        assert_eq!(join("https://a.b/c/d?x=1", "?y=http://z/"), "https://a.b/c/d?y=http://z/");
        assert_eq!(join("https://a.b/c/d", "e?u=http://z/"), "https://a.b/c/e?u=http://z/");
        assert_eq!(host("https://u:p@h.com:8/x@y"), "h.com:8");
    }
    #[test]
    fn hostile_names() {
        assert_eq!(clean_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_name("..\\.bashrc"), "bashrc");
        assert_eq!(clean_name("a\nb"), "a_b");
        assert_eq!(clean_name("/"), "download");
    }
}
