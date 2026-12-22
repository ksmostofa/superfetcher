//! ftp, ftps and sftp links, through the curl that every system now ships.
use crate::{Opts, deliver, fetch::{LIMIT, STOP}, net::url_name, ui::Ui, util::*};
use std::{fs, path::Path, process::{Command, Stdio}, sync::atomic::Ordering::SeqCst, thread, time::Duration};

pub fn is_ftp(url: &str) -> bool {
    ["ftp://", "ftps://", "sftp://"].iter().any(|s| url.starts_with(s))
}

pub fn get(url: &str, o: &Opts, dir: &Path) -> Res<()> {
    let shop = deliver::workshop(dir, url)?;
    let lock = deliver::hold(&shop)?;
    let file = shop.join(url_name(url));
    let tool = if cfg!(windows) { "curl.exe" } else if Path::new("/usr/bin/curl").exists() { "/usr/bin/curl" } else { "curl" };
    let mut ui = Ui::new(&url_name(url), o.json, o.quiet);
    let size = Command::new(tool).args(["-q", "-sI", "--connect-timeout", "15", "--max-time", "30", "--", url]).output().ok()
        .and_then(|r| String::from_utf8_lossy(&r.stdout).lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:")?.trim().parse().ok()));
    let mut c = Command::new(tool);
    // -C -: carry on from what is already in the file.
    c.args(["-q", "-sS", "--fail", "-C", "-", "--retry", "3", "--retry-max-time", "45", "--connect-timeout", "15", "--speed-limit", "1", "--speed-time", "60"]);
    let limit = LIMIT.load(SeqCst);
    if limit > 0 {
        c.args(["--limit-rate", &limit.to_string()]);
    }
    let mut child = c.arg("-o").arg(&file).args(["--", url]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()
        .or_else(|_| fail(USAGE, "FTP links need curl"))?;
    let had = fs::metadata(&file).map_or(0, |m| m.len());
    let status = loop {
        if STOP.load(SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            ui.say("Paused. Run it again to continue.");
            return fail(PAUSED, "Paused");
        }
        let now = fs::metadata(&file).map_or(0, |m| m.len());
        ui.progress(now, now.saturating_sub(had), size, 1);
        if let Some(s) = child.try_wait()? {
            break s;
        }
        thread::sleep(Duration::from_millis(100));
    };
    if !status.success() {
        let mut said = String::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = std::io::Read::read_to_string(&mut e, &mut said);
        }
        let code = if [9, 78].contains(&status.code().unwrap_or(0)) { NOT_FOUND } else { NETWORK };
        if code == NOT_FOUND {
            drop(lock);
            let _ = fs::remove_dir_all(&shop);
        }
        return fail(code, said.lines().last().unwrap_or("The server did not answer").trim_start_matches("curl: ").to_string());
    }
    let got = fs::metadata(&file)?.len();
    drop(lock);
    deliver::hand_over(&mut ui, o, url, &shop, &file, dir, None, got.saturating_sub(had))
}
