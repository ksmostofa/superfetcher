//! Sharing a torrent after it is downloaded, for as long as the person said.
//!
//! The files are finished and belong to the person now, so they are only ever read:
//! the engine gets a storage that cannot write, resize, move or delete.
use crate::{app::{Queue, Shared, now}, fetch::{LIMIT, STOP}, util::*};
use anyhow::{Context, bail};
use librqbit::{
    AddTorrent, AddTorrentOptions, ListenerOptions, ManagedTorrentShared, Session, SessionOptions, TorrentMetadata, limits::LimitsConfig,
    storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage},
};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    num::NonZeroU32,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, atomic::Ordering::SeqCst},
    thread,
    time::Duration,
};

/// How long to share: until this many times the size was given, for so many seconds, or until told to stop.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Rule { Times(f64), Seconds(u64), Always }

/// "2", "1.5x", "24h", "7d" or "always". Off is no rule at all.
pub fn rule(s: &str) -> Option<Rule> {
    let s = s.trim().to_lowercase();
    if s == "always" {
        return Some(Rule::Always);
    }
    let number = |s: &str| s.parse::<f64>().ok().filter(|n| *n > 0. && *n <= 10_000.);
    match (s.strip_suffix('h'), s.strip_suffix('d')) {
        (Some(h), _) => number(h).map(|h| Rule::Seconds((h * 3600.) as u64)),
        (_, Some(d)) => number(d).map(|d| Rule::Seconds((d * 86400.) as u64)),
        _ => number(s.trim_end_matches(['x', '×'])).map(Rule::Times),
    }
}

fn enough(rule: Rule, gave: u64, size: u64, seconds: u64) -> bool {
    match rule {
        Rule::Times(n) => gave as f64 >= size as f64 * n,
        Rule::Seconds(s) => seconds >= s,
        Rule::Always => false,
    }
}

#[cfg(test)]
#[test]
fn rules() {
    assert_eq!(["2", "1.5x", "24h", "7d", "Always"].map(|s| rule(s).unwrap()), [Rule::Times(2.), Rule::Times(1.5), Rule::Seconds(86400), Rule::Seconds(604800), Rule::Always]);
    assert!(["", "off", "0", "-1", "h", "nan", "inf"].iter().all(|s| rule(s).is_none()));
    assert!(enough(Rule::Times(2.), 200, 100, 0) && !enough(Rule::Times(2.), 199, 100, 1 << 40));
    assert!(enough(Rule::Seconds(60), 0, 100, 60) && !enough(Rule::Always, 1 << 40, 1, 1 << 40));
}

/// Where the app keeps the .torrent of a download, so that sharing needs nobody else to begin.
pub fn sheet(g: &Queue, id: u64) -> PathBuf {
    g.folder().join("torrents").join(format!("{id}.torrent"))
}

/// Begins, or goes on, sharing a finished item. Does nothing if that is off or it was no whole torrent.
pub fn start(q: &Shared, g: &mut Queue, id: u64) {
    let file = sheet(g, id);
    let on = rule(g.settings["share"].as_str().unwrap_or("")).is_some();
    let Some(i) = g.item(id) else { return drop(fs::remove_file(file)) };
    let path = i["path"].as_str().map(PathBuf::from).filter(|_| on && i["state"] == "done" && file.is_file());
    i["giving"] = Value::Null;
    let Some(path) = path else { return drop(fs::remove_file(file)) };
    let child = std::env::current_exe().and_then(|me| Command::new(me).arg("--give").arg(&file).arg(&path).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn());
    let Ok(mut c) = child else { return };
    i["giving"] = true.into();
    let had = i["gave"].as_u64().unwrap_or(0);
    let out = c.stdout.take().unwrap();
    g.giving.insert(id, c);
    g.share_limit();
    let q = q.clone();
    thread::spawn(move || {
        for v in BufReader::new(out).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<Value>(&l).ok()) {
            let mut g = q.lock().unwrap();
            let until = rule(g.settings["share"].as_str().unwrap_or(""));
            let Some(i) = g.item(id).filter(|i| i["giving"] == true) else { continue };
            if v["event"] == "error" {
                i["note"] = v["message"].clone();
                continue;
            }
            i["gave"] = (had + v["gave"].as_u64().unwrap_or(0)).into();
            i["port"] = v["port"].clone();
            let since = now().saturating_sub(i["finished"].as_u64().unwrap_or(0));
            if until.is_none_or(|r| enough(r, i["gave"].as_u64().unwrap_or(0), i["size"].as_u64().unwrap_or(0), since)) {
                stop(&mut g, id);
            }
        }
        let mut g = q.lock().unwrap();
        let child = g.giving.remove(&id);
        if let Some(i) = g.item(id) {
            i["giving"] = Value::Null;
        }
        g.share_limit();
        g.save();
        let _ = fs::remove_file(sheet(&g, id));
        drop(g);
        child.map(|mut c| c.wait());
    });
}

pub fn stop(g: &mut Queue, id: u64) {
    if let Some(c) = g.giving.get_mut(&id) {
        drop(c.stdin.take());
    }
    if let Some(i) = g.item(id) {
        i["giving"] = Value::Null;
    }
}

/// The finished files, as the torrent knows them. They can be read and nothing else.
#[derive(Clone)]
struct Shelf {
    at: PathBuf,
    files: Arc<Vec<Option<PathBuf>>>,
}

/// Where each file of the torrent ended up. What came as one file or one folder was handed over under its own name.
fn places(at: &Path, names: &[Option<PathBuf>]) -> Vec<Option<PathBuf>> {
    let first = |p: &PathBuf| p.components().next().map(|c| c.as_os_str().to_owned());
    let mut tops = names.iter().flatten().map(first);
    let top = tops.next();
    let one = tops.all(|t| Some(&t) == top.as_ref());
    names.iter().map(|n| n.as_ref().map(|n| {
        let rest: PathBuf = n.components().skip(one as usize).collect();
        if rest.as_os_str().is_empty() { at.into() } else { at.join(rest) }
    })).collect()
}

#[cfg(test)]
#[test]
fn finds_its_files() {
    let p = |n: &[&str]| places(Path::new("out/x"), &n.iter().map(|n| (!n.is_empty()).then(|| n.into())).collect::<Vec<_>>()).into_iter().map(|p| p.map(|p| p.to_string_lossy().replace('\\', "/"))).collect::<Vec<_>>();
    assert_eq!(p(&["film.mp4"]), [Some("out/x".into())]);
    assert_eq!(p(&["a", "b/c"]), [Some("out/x/a".into()), Some("out/x/b/c".into())]);
    assert_eq!(p(&["b/a", "", "b/c/d"]), [Some("out/x/a".into()), None, Some("out/x/c/d".into())]);
}

impl StorageFactory for Shelf {
    type Storage = Shelf;
    fn create(&self, _: &ManagedTorrentShared, m: &TorrentMetadata) -> anyhow::Result<Shelf> {
        // Padding only fills up a piece and was never saved.
        let names: Vec<_> = m.file_infos.iter().map(|f| (!f.attrs.padding).then(|| f.relative_filename.clone())).collect();
        Ok(Shelf { at: self.at.clone(), files: Arc::new(places(&self.at, &names)) })
    }
    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

impl TorrentStorage for Shelf {
    fn init(&mut self, _: &ManagedTorrentShared, _: &TorrentMetadata) -> anyhow::Result<()> {
        Ok(())
    }
    fn pread_exact(&self, n: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        // Opened each time, so the person can still move or delete the file, on Windows too.
        let mut f = File::open(self.files.get(n).and_then(Option::as_ref).context("no such file")?)?;
        std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(offset))?;
        Ok(f.read_exact(buf)?)
    }
    fn pwrite_all(&self, _: usize, _: u64, _: &[u8]) -> anyhow::Result<()> {
        bail!("finished files are not written to")
    }
    fn remove_file(&self, _: usize, _: &Path) -> anyhow::Result<()> {
        Ok(())
    }
    fn remove_directory_if_empty(&self, _: &Path) -> anyhow::Result<()> {
        Ok(())
    }
    fn ensure_file_length(&self, _: usize, _: u64) -> anyhow::Result<()> {
        Ok(())
    }
    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(self.clone()))
    }
}

/// `superfetcher --give TORRENT PATH`: what the app runs. Ends when its stdin closes.
pub fn run(args: &[String]) -> i32 {
    let [torrent, path] = args else { return USAGE };
    thread::spawn(|| {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if let Some(n) = line.strip_prefix("limit ").and_then(|n| n.parse().ok()) {
                LIMIT.store(n, SeqCst);
            }
        }
        STOP.store(true, SeqCst);
    });
    let done = fs::read(torrent).map_err(Fail::from).and_then(|b| {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
        let r = rt.block_on(give(b, Path::new(path)));
        rt.shutdown_timeout(Duration::from_secs(2));
        r
    });
    match done {
        Ok(()) => 0,
        Err(f) => {
            println!("{}", json!({"event": "error", "message": f.msg}));
            f.code
        }
    }
}

async fn give(torrent: Vec<u8>, at: &Path) -> Res<()> {
    let plain = |e: anyhow::Error| Fail { code: NETWORK, msg: format!("Sharing did not work: {e}") };
    let speed = || NonZeroU32::new(LIMIT.load(SeqCst).min(u32::MAX as u64) as u32);
    let home = at.parent().unwrap_or(Path::new(".")).to_path_buf();
    let open = |listen| Session::new_with_opts(home.clone(), SessionOptions { listen, ratelimits: LimitsConfig { upload_bps: speed(), download_bps: None }, ..Default::default() });
    let session = match open(Some(ListenerOptions::default())).await {
        Ok(s) => s,
        Err(_) => open(None).await.map_err(plain)?, // we can still call others
    };
    let shelf = Shelf { at: at.into(), files: Arc::default() };
    // Paused, so that it only checks the files. If they are not what the torrent says, it must not go and fetch them.
    let opts = AddTorrentOptions { paused: true, overwrite: true, output_folder: Some(home.to_string_lossy().into()), storage_factory: Some(shelf.boxed()), ..Default::default() };
    let h = session.add_torrent(AddTorrent::from_bytes(torrent), Some(opts)).await.map_err(plain)?.into_handle().ok_or(Fail { code: NETWORK, msg: "Sharing did not work: it is empty".into() })?;
    tokio::select! {
        r = h.wait_until_initialized() => r.map_err(plain)?,
        _ = async { while !STOP.load(SeqCst) { tokio::time::sleep(Duration::from_millis(200)).await } } => return Ok(()),
    }
    if !h.stats().finished {
        return fail(NOT_FOUND, "Sharing stopped: the files were moved or changed");
    }
    session.unpause(&h).await.map_err(plain)?;
    let mut limit = speed();
    while !STOP.load(SeqCst) {
        let s = h.stats();
        if let Some(e) = s.error {
            return fail(NETWORK, format!("Sharing stopped: {e}"));
        }
        let mut out = std::io::stdout();
        let _ = writeln!(out, "{}", json!({"event": "gave", "gave": s.uploaded_bytes, "port": session.listen_addr().map(|a| a.port())})).and_then(|_| out.flush());
        if speed() != limit {
            limit = speed();
            session.ratelimits.set_upload_bps(limit);
        }
        for _ in 0..5 {
            if !STOP.load(SeqCst) { tokio::time::sleep(Duration::from_millis(200)).await }
        }
    }
    session.stop().await;
    Ok(())
}
