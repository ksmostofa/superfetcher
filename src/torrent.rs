//! Magnet links and .torrent files, through the librqbit engine. It shares
//! while it downloads and stops when it is done.
use crate::{Opts, deliver, fetch::{LIMIT, STOP}, ui::Ui, util::*};
use librqbit::{AddTorrent, AddTorrentOptions, Session, SessionOptions, limits::LimitsConfig};
use std::{num::NonZeroU32, path::Path, sync::atomic::Ordering::SeqCst, time::{Duration, Instant}};

pub fn is_magnet(url: &str) -> bool {
    url.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("magnet:"))
}

/// The name in a magnet link, for showing before anything is known.
pub fn magnet_name(url: &str) -> String {
    let dn = url.split(['?', '&']).find_map(|p| p.strip_prefix("dn=")).map(|n| crate::net::percent_decode_plus(n));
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
    let adding = session.add_torrent(what, Some(opts));
    tokio::pin!(adding);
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
    let h = added.into_handle().ok_or_else(|| plain("it is empty"))?;
    let name = h.name().map_or(label, |n| crate::net::clean_name(&n));
    ui.rename(&name);
    let (mut limit, mut moved, mut last) = (LIMIT.load(SeqCst), Instant::now(), 0);
    loop {
        let s = h.stats();
        if let Some(e) = s.error {
            return fail(NETWORK, e);
        }
        let fetched = s.live.as_ref().map_or(0, |l| l.snapshot.fetched_bytes);
        ui.progress(s.progress_bytes, fetched, Some(s.total_bytes), s.live.as_ref().map_or(0, |l| l.snapshot.peer_stats.live as usize));
        if s.finished {
            session.stop().await;
            drop(lock);
            // One file goes out as itself, several as a folder.
            let inside: Vec<_> = std::fs::read_dir(&files)?.flatten().map(|e| e.path()).collect();
            let made = match &inside[..] {
                [one] => one.clone(),
                _ => {
                    let named = shop.join(&name);
                    std::fs::rename(&files, &named)?;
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
