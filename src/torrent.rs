//! Magnet links and .torrent files, through the librqbit engine. It shares
//! while it downloads and stops when it is done.
use crate::{Opts, deliver, play, fetch::{LIMIT, STOP}, ui::Ui, util::*};
use librqbit::{ManagedTorrent, AddTorrent, AddTorrentOptions, Session, SessionOptions, limits::LimitsConfig};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use std::{collections::HashSet, fs, num::NonZeroU32, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::Ordering::SeqCst}, time::{Duration, Instant}};

/// Which files to get, when that changes while it runs.
pub static ONLY: Mutex<Option<String>> = Mutex::new(None);

/// `*` stands for anything; capitals do not matter.
fn like(pattern: &str, name: &str) -> bool {
    let (p, mut n) = (pattern.to_lowercase(), &*name.to_lowercase());
    let parts: Vec<&str> = p.split('*').collect();
    if parts.len() == 1 {
        return n == p;
    }
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            let Some(r) = n.strip_prefix(part) else { return false };
            n = r;
        } else if i == parts.len() - 1 {
            return n.ends_with(part);
        } else {
            let Some(at) = n.find(part) else { return false };
            n = &n[at + part.len()..];
        }
    }
    true
}

/// "1,3-5" or "*.pdf,*.epub" as positions in the list.
pub fn chosen(which: &str, files: &[(PathBuf, u64)]) -> HashSet<usize> {
    which.split(',').map(str::trim).filter(|w| !w.is_empty()).flat_map(|w| {
        let (a, b) = w.split_once('-').unwrap_or((w, w));
        let n = a.parse::<usize>().ok().zip(b.parse::<usize>().ok());
        files.iter().enumerate().filter(move |(i, f)| match n {
            Some((a, b)) => (a..=b).contains(&(i + 1)),
            None => like(w, &f.0.to_string_lossy()) || f.0.file_name().is_some_and(|x| like(w, &x.to_string_lossy())),
        }).map(|f| f.0)
    }).collect()
}

#[cfg(test)]
#[test]
fn choices() {
    let f: Vec<_> = ["a/One.PDF", "a/two.txt", "three.pdf.part"].map(|p| (PathBuf::from(p), 1)).into();
    let get = |w| { let mut v: Vec<_> = chosen(w, &f).into_iter().collect(); v.sort(); v };
    assert_eq!(get("*.pdf"), [0]);
    assert_eq!(get("3, 1"), [0, 2]);
    assert_eq!(get("2-3"), [1, 2]);
    assert_eq!(get("*t*o*"), [1]);
    assert_eq!(get("two.txt,a/*"), [0, 1]);
    assert!(get("nothing").is_empty() && get("9").is_empty() && get("").is_empty());
}

pub fn is_magnet(url: &str) -> bool {
    url.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("magnet:"))
}

/// The name in a magnet link, for showing before anything is known.
pub fn magnet_name(url: &str) -> String {
    let dn = url.split(['?', '&']).find_map(|p| p.strip_prefix("dn=")).map(crate::net::percent_decode_plus);
    dn.map_or("Torrent".into(), |n| crate::net::clean_name(&n))
}

pub fn get(url: &str, file: Option<Vec<u8>>, o: &Opts, dir: &Path) -> Res<()> {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let r = rt.block_on(run(url, file, o, dir));
    rt.shutdown_timeout(Duration::from_secs(2));
    r
}

fn plain(e: impl std::fmt::Display) -> Fail {
    Fail { code: NETWORK, msg: format!("The torrent could not be opened: {e}") }
}

/// Reads one file from `at` on, as a player would. The engine gets first what is read next.
async fn watch(h: Arc<ManagedTorrent>, n: usize, at: u64) -> Option<()> {
    let (mut f, mut pos, mut buf) = (h.stream(n).await.ok()?, at, vec![0; 1 << 20]);
    f.seek(std::io::SeekFrom::Start(at)).await.ok()?;
    loop {
        play::tell(at, pos);
        match f.read(&mut buf).await.ok()? {
            0 => return Some(()),
            n => pos += n as u64,
        }
    }
}

/// Drops folders with nothing in them. `remove_dir` refuses all others.
fn prune(dir: &Path) {
    for d in fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        prune(&d);
        let _ = fs::remove_dir(d);
    }
}

fn limits() -> LimitsConfig {
    let bps = NonZeroU32::new(LIMIT.load(SeqCst).min(u32::MAX as u64) as u32);
    LimitsConfig { download_bps: bps, upload_bps: bps }
}

async fn run(url: &str, file: Option<Vec<u8>>, o: &Opts, dir: &Path) -> Res<()> {
    let shop = deliver::workshop(dir, url)?;
    let lock = deliver::hold(&shop)?;
    let files = shop.join("files");
    let label = if is_magnet(url) { magnet_name(url) } else { crate::net::url_name(url) };
    let mut ui = Ui::new(&label, o.json, o.quiet);
    let session = Session::new_with_opts(files.clone(), SessionOptions { ratelimits: limits(), ..Default::default() }).await.map_err(plain)?;
    let what = match file {
        Some(b) => AddTorrent::from_bytes(b),
        None => AddTorrent::from_url(url),
    };
    let opts = AddTorrentOptions {
        overwrite: true, // only ever our own hidden folder
        output_folder: Some(files.to_string_lossy().into()),
        ..Default::default()
    };
    ui.say("Looking for people who have it...");
    let begun = Instant::now();
    let mut adding = Box::pin(session.add_torrent(what, Some(opts)));
    let added = loop {
        tokio::select! {
            r = &mut adding => break r.map_err(plain)?,
            _ = tokio::time::sleep(Duration::from_millis(200)) => {
                if STOP.load(SeqCst) {
                    return fail(PAUSED, "Paused");
                }
                if begun.elapsed() > Duration::from_secs(180) {
                    return fail(NETWORK, "Nobody seems to have this torrent right now");
                }
            }
        }
    };
    drop(adding);
    let h = added.into_handle().ok_or_else(|| plain("it is empty"))?;
    let name = h.name().map_or(label, |n| crate::net::clean_name(&n));
    ui.rename(&name);
    let all: Vec<(PathBuf, u64)> = h.with_metadata(|m| m.file_infos.iter().map(|f| (f.relative_filename.clone(), f.len)).collect()).map_err(plain)?;
    if all.len() > 1 {
        ui.event(serde_json::json!({"event": "files", "files": all.iter().map(|f| serde_json::json!({"name": f.0, "size": f.1})).collect::<Vec<_>>()}));
    }
    // What is wanted, and what the engine has been told so far.
    let (mut wish, mut picked): (Option<HashSet<usize>>, Option<HashSet<usize>>) = (None, None);
    if let Some(w) = o.only.as_deref() {
        let s = chosen(w, &all);
        if s.is_empty() {
            session.stop().await;
            let list: String = all.iter().enumerate().map(|(i, f)| format!("\n{:>4}  {:>7}  {}", i + 1, crate::ui::size(f.1), f.0.display())).collect();
            return fail(USAGE, format!("Pick from these with --only, by number or name:{list}"));
        }
        wish = Some(s);
    }
    let mut eyes: Option<tokio::task::JoinHandle<Option<()>>> = None;
    let (mut limit, mut moved, mut last) = (LIMIT.load(SeqCst), Instant::now(), 0);
    loop {
        let s = h.stats();
        if let Some(e) = s.error {
            return fail(NETWORK, e);
        }
        let fetched = s.live.as_ref().map_or(0, |l| l.snapshot.fetched_bytes);
        ui.progress(s.progress_bytes, fetched, Some(s.total_bytes), s.live.as_ref().map_or(0, |l| l.snapshot.peer_stats.live as usize));
        let change = ONLY.lock().unwrap().take();
        if let Some(w) = change.map(|w| chosen(&w, &all)).filter(|w| !w.is_empty()) {
            wish = Some(w);
        }
        if let Some(at) = play::wanted().filter(|_| play::fresh()) {
            if let Some(e) = eyes.take() {
                e.abort();
                let _ = e.await;
            }
            let own = (play::WHICH.load(SeqCst) as usize).checked_sub(1).filter(|n| *n < all.len());
            if let Some(n) = own.or_else(|| play::main_one(all.iter().map(|f| (f.0.to_str().unwrap_or(""), f.1)))) {
                let (path, len) = &all[n];
                play::part(&files.join(path), &path.file_name().unwrap_or_default().to_string_lossy(), Some(*len));
                eyes = Some(tokio::spawn(watch(h.clone(), n, at.min(*len))));
            }
        }
        let mut told = false;
        if let Some(w) = wish.take_if(|w| picked.as_ref() != Some(w)) {
            // It refuses while it is still starting. Then ask again in a moment.
            told = true;
            match session.update_only_files(&h, &w).await {
                Ok(()) => picked = Some(w),
                Err(_) => wish = Some(w),
            }
        }
        if s.finished && !told {
            if let Some(e) = eyes.take() {
                e.abort();
                let _ = e.await;
            }
            // Only a whole torrent can be shared later: of others the pieces are incomplete.
            if let Some(k) = o.keep.as_ref().filter(|_| picked.is_none()) {
                let sheet = h.with_metadata(|m| m.torrent_bytes.clone()).map_err(plain)?;
                let _ = k.parent().map(fs::create_dir_all);
                let _ = fs::write(k, &sheet);
                ui.event(serde_json::json!({"event": "gave", "gave": s.uploaded_bytes}));
            }
            session.stop().await;
            drop((lock, h, session));
            // Pieces do not end where files do, so parts of the others came along.
            if let Some(p) = &picked {
                all.iter().enumerate().filter(|(i, _)| !p.contains(i)).for_each(|(_, f)| drop(fs::remove_file(files.join(&f.0))));
                prune(&files);
            }
            // One file goes out as itself, several as a folder.
            let inside: Vec<_> = std::fs::read_dir(&files)?.flatten().map(|e| e.path()).collect();
            let made = match &inside[..] {
                [one] => one.clone(),
                _ => {
                    let named = shop.join(&name);
                    deliver::rename(&files, &named)?;
                    named
                }
            };
            return deliver::hand_over(&mut ui, o, url, &shop, &made, dir, Some("torrent"), fetched);
        }
        if STOP.load(SeqCst) {
            session.stop().await;
            ui.say("Paused. Run it again to continue.");
            return fail(PAUSED, "Paused");
        }
        if s.progress_bytes != last {
            (last, moved) = (s.progress_bytes, Instant::now());
        }
        if moved.elapsed() > Duration::from_secs(600) {
            return fail(NETWORK, "Nobody has sent anything for ten minutes. Try again later to continue");
        }
        if LIMIT.load(SeqCst) != limit {
            limit = LIMIT.load(SeqCst);
            session.ratelimits.set_download_bps(limits().download_bps);
            session.ratelimits.set_upload_bps(limits().upload_bps);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
