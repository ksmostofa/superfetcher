//! For downloads made of files we do not write ourselves (torrents, videos):
//! they are built in a hidden folder and handed over only when complete.
use crate::{Opts, ui::{Ui, size as human, span}, util::*};
use serde_json::json;
use std::{fs, path::{Path, PathBuf}};

/// The hidden folder for this source. The same source gets the same one, so it resumes.
pub fn workshop(dir: &Path, source: &str) -> Res<PathBuf> {
    let mut id = Sha::new();
    id.update(source.as_bytes());
    let p = dir.join(format!(".superfetcher-{}", &id.hex()[..12]));
    fs::create_dir_all(&p)?;
    Ok(p)
}

/// One run at a time per folder.
pub fn hold(shop: &Path) -> Res<fs::File> {
    let f = fs::File::create(shop.join(".lock"))?;
    if taken(&f) {
        return fail(DISK, "This is already being downloaded by another run");
    }
    Ok(f)
}

fn weigh(p: &Path) -> u64 {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::read_dir(p).into_iter().flatten().flatten().map(|e| weigh(&e.path())).sum(),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

/// Windows refuses to move what anyone still has open: the torrent engine letting go,
/// or a virus scanner having a look. That passes, so ask again for a while.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let begun = std::time::Instant::now();
    loop {
        match fs::rename(from, to) {
            Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied && begun.elapsed().as_secs() < 10 => std::thread::sleep(std::time::Duration::from_millis(100)),
            r => return r,
        }
    }
}

pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && e.len() < 8 && !e.contains(' ') => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    let mut names = std::iter::once(name.to_string()).chain((1..).map(|i| format!("{stem}-{i}{ext}")));
    dir.join(names.find(|n| fs::symlink_metadata(dir.join(n)).is_err()).unwrap())
}

/// Moves `made` (a file or folder inside `shop`) to where the user wants it.
#[allow(clippy::too_many_arguments)]
pub fn hand_over(ui: &mut Ui, o: &Opts, url: &str, shop: &Path, made: &Path, dir: &Path, how: Option<&str>, net: u64) -> Res<()> {
    let name = crate::net::clean_name(&made.file_name().unwrap_or_default().to_string_lossy());
    let to = match &o.out {
        Some(p) if !p.is_dir() => p.clone(),
        Some(p) => free_name(p, &name),
        None => {
            let dir = o.folder(dir, &name);
            fs::create_dir_all(&dir)?;
            free_name(&dir, &name)
        }
    };
    let size = weigh(made);
    rename(made, &to)?;
    if shop != made {
        let _ = fs::remove_file(shop.join(".lock"));
        let _ = fs::remove_dir_all(shop);
    }
    let secs = ui.elapsed().as_secs_f64();
    let checked = if how.is_some() { ", checksum verified" } else { "" };
    ui.ok(&format!("{}  {} in {}{checked}", to.strip_prefix(".").unwrap_or(&to).display(), human(size), span(secs)));
    ui.event(json!({"event": "done", "url": url, "path": to, "size": size, "sha256": null, "verified_against": how,
        "network_bytes": net, "reused_bytes": 0, "seconds": (secs * 1000.).round() / 1000.}));
    Ok(())
}
