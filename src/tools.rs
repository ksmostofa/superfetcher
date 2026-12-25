//! yt-dlp knows where a thousand sites keep their videos. Where it is missing we get it once, the
//! first time it is needed, so that the program itself stays small. On a phone it also needs
//! Python: that one comes from python.org, and our own program runs it.
use crate::{Opts, net::Net, ui::Ui, util::*};
use serde_json::json;
use std::{fs, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering::SeqCst}}, thread, time::Duration};

const YTDLP: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/";
/// (kind of processor, checksum) of python-3.14.11-*-linux-android.tar.gz
const PYTHON: [(&str, &str); 2] = [
    ("aarch64", "7d4ee7897a964d7045a4f0938d19491583a5e747165d69ad25dfa038189e8ab4"),
    ("x86_64", "01b813a6500a0408a5294883dec293ccd8aff1c8a906e4701aa097176c4b0cd0"),
];

/// The same from github.com/astral-sh/python-build-standalone, for computers without one. Only photo pages need it there.
const APART: &str = "https://github.com/astral-sh/python-build-standalone/releases/download/20261215/cpython-3.14.11%2B20261215-";
const APARTS: [(&str, &str, &str, &str); 6] = [
    ("macos", "aarch64", "aarch64-apple-darwin", "31560ea435133f1f81691492e56a84471e618ce242a835eb87e24c79c57c993c"),
    ("macos", "x86_64", "x86_64-apple-darwin", "9e108fdb39f20ebcd1e618c3ece8d34e9b98731429e5f81729c867e94604b191"),
    ("windows", "aarch64", "aarch64-pc-windows-msvc", "4293429d2be4d04c44dfa43310d4e58a96a4c15e57209285837b92fdf5bc04a6"),
    ("windows", "x86_64", "x86_64-pc-windows-msvc", "2f672c11688b2da2978d8cdad544ae6b8260e015a913f0890b57855da0d7a69d"),
    ("linux", "aarch64", "aarch64-unknown-linux-gnu", "0d5e1d3b73331d78d11d2d8653f20fb6efb1ac2fac62845cd7fdd87dc2da2758"),
    ("linux", "x86_64", "x86_64-unknown-linux-gnu", "af8720bd1e0d71d84f3da6cbf0d8ac93fc1bc381e868f173c880a3f134bd0b19"),
];
/// What gallery-dl leans on.
const WHEELS: [(&str, &str); 5] = [
    ("a0/f4/c67b0b3f1b9245e8d266f0f112c500d50e5b4e83cb6f3b71b6528104182a/requests-2.34.2-py3-none-any.whl", "2a0d60c172f83ac6ab31e4554906c0f3b3588d37b5cb939b1c061f4907e278e0"),
    ("2a/6c/4df62db7d535c9b55abf7dfc92f86f15234eb82f7f45ce9ffc2be9f70743/urllib3-2.8.1-py3-none-any.whl", "12e17a1ecf5a4b92c85b50e43c624b039033bf0ffadb98f77cd8e53fa57b0435"),
    ("30/a7/caf58945e4b58d65a2e1600a58874c054186ed409c4ea39de423a0862dcb/idna-3.22-py3-none-any.whl", "31a31af1332d71003834bba75d6ace36b5c68932a27e803d745d3fb0e78988e4"),
    ("6d/39/5eec3296860b94ac20bb8ed807725b88f6adfab3f343df592afd975f5f86/certifi-2026.11.20-py3-none-any.whl", "7422df25243767b9877031a2248cb14d09ddac9beee846f4cef3d5c9191d488f"),
    ("d2/0d/07ab8eb9b7015274353eac2add4067bde1ab1b51912bbae505392905eedd/charset_normalizer-3.5.3-py3-none-any.whl", "96e268b0cbda016ac519513294fcd17032264085b600abaac58b93049477e132"),
];

/// Say how far getting ready is, one JSON line at a time: for downloads that the app started.
pub static TELL: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicU64 = AtomicU64::new(0);
/// Bytes of the files that are here, and of the one that is coming.
static GOT: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
pub const READY: &str = "Getting ready for videos, just this once";

/// The file that is coming has this much.
pub fn here(n: u64) {
    if BUSY.load(SeqCst) > 0 { GOT[1].store(n, SeqCst) }
}

/// What this program itself has fetched while getting ready. None: it is not doing that.
pub fn getting() -> Option<u64> {
    (BUSY.load(SeqCst) > 0).then(|| GOT[0].load(SeqCst) + GOT[1].load(SeqCst))
}

/// As long as it lives, people hear that something is being prepared.
struct Busy;
impl Busy {
    fn new() -> Self {
        if BUSY.fetch_add(1, SeqCst) == 0 {
            GOT.iter().for_each(|g| g.store(0, SeqCst));
            if TELL.load(SeqCst) {
                thread::spawn(|| while let Some(n) = getting() {
                    Ui::new("", true, false).event(json!({"event": "stage", "stage": READY, "ready": n}));
                    thread::sleep(Duration::from_millis(500));
                });
            }
        }
        Busy
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        if BUSY.fetch_sub(1, SeqCst) == 1 && TELL.load(SeqCst) {
            Ui::new("", true, false).event(json!({"event": "stage", "stage": ""}));
        }
    }
}

fn own() -> Option<PathBuf> {
    Some(crate::index::data_dir()?.join("bin"))
}

/// yt-dlp, ready to be given arguments. None: it is not here.
pub fn ytdlp() -> Option<Command> {
    let own = own()?;
    let name = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
    if cfg!(target_os = "android") {
        if !own.join(name).is_file() { return None }
        let mut c = snake(&own)?;
        c.arg(own.join(name));
        return Some(c);
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).chain([own]).map(|d| d.join(name)).find(|p| p.is_file()).map(Command::new)
}

/// Python, whichever there is.
fn snake(own: &Path) -> Option<Command> {
    let base = own.join("python");
    if cfg!(target_os = "android") {
        if !base.join("ready").is_file() { return None }
        let mut c = Command::new(std::env::current_exe().ok()?);
        c.arg("--python").env("PYTHONHOME", &base).env("LD_LIBRARY_PATH", base.join("lib")).env("SSL_CERT_FILE", base.join("certs.pem")).env("REQUESTS_CA_BUNDLE", base.join("certs.pem")).env("PYTHONDONTWRITEBYTECODE", "1");
        return Some(c);
    }
    let mine = if cfg!(windows) { base.join("python.exe") } else { base.join("bin/python3") };
    // Windows and Mac have things called python that only open a shop window.
    let all: Vec<PathBuf> = if cfg!(windows) { vec![mine] } else if cfg!(target_os = "macos") { vec![mine, "/opt/homebrew/bin/python3".into(), "/usr/local/bin/python3".into()] } else { vec![mine, "/usr/bin/python3".into(), "/usr/local/bin/python3".into()] };
    all.into_iter().filter(|p| p.is_file()).find(|p| {
        Command::new(p).args(["-c", "import sys, ssl, sqlite3; sys.exit(sys.version_info < (3, 9))"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    }).map(Command::new)
}

/// gallery-dl, which knows the photo pages.
pub fn gallery() -> Option<Command> {
    let own = own()?;
    if !cfg!(target_os = "android") {
        let name = if cfg!(windows) { "gallery-dl.exe" } else { "gallery-dl" };
        if let Some(p) = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join(name)).find(|p| p.is_file()) {
            return Some(Command::new(p));
        }
    }
    let wheels = own.join("wheels");
    if !wheels.join("gallery_dl.whl").is_file() { return None }
    let mut c = snake(&own)?;
    let all = WHEELS.iter().map(|w| wheels.join(w.0.rsplit('/').next().unwrap_or(""))).chain([wheels.join("gallery_dl.whl")]);
    c.env("PYTHONPATH", std::env::join_paths(all).ok()?).args(["-m", "gallery_dl"]);
    Some(c)
}

/// The same as `prepare`, for photo pages.
pub fn prepare_gallery() -> Res<()> {
    let Some(own) = own() else { return fail(DISK, "No home folder") };
    let main = own.join("wheels/gallery_dl.whl");
    let old = fs::metadata(&main).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(7 * 86400)));
    if gallery().is_some() && !old {
        return Ok(());
    }
    let _busy = Busy::new();
    fs::create_dir_all(own.join("wheels"))?;
    let lock = fs::File::create(own.join(".lock"))?;
    let _ = lock.lock();
    if snake(&own).is_none() {
        if cfg!(target_os = "android") {
            let Some((cpu, sum)) = PYTHON.iter().find(|p| p.0 == std::env::consts::ARCH) else { return fail(USAGE, "This needs a phone with a 64-bit processor") };
            python(&own, &own.join("python"), cpu, sum)?;
        } else {
            let Some(p) = APARTS.iter().find(|p| p.0 == std::env::consts::OS && p.1 == std::env::consts::ARCH) else { return fail(USAGE, "Photo pages need gallery-dl. Install it first") };
            let (pack, work) = (own.join("python.tar.gz"), own.join("python.new"));
            fetch(&format!("{APART}{}-install_only_stripped.tar.gz", p.2), &pack, Some(p.3))?;
            let _ = fs::remove_dir_all(&work);
            fs::create_dir_all(&work)?;
            let ok = Command::new("tar").arg("-xzf").arg(&pack).arg("-C").arg(&work).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
            let _ = fs::remove_file(&pack);
            if !ok { return fail(DISK, "There is not enough room to get ready for photos") }
            let _ = fs::remove_dir_all(own.join("python"));
            crate::deliver::rename(&work.join("python"), &own.join("python"))?;
            let _ = fs::remove_dir_all(&work);
        }
    }
    for (at, sum) in WHEELS {
        let to = own.join("wheels").join(at.rsplit('/').next().unwrap_or(""));
        if !to.is_file() { fetch(&format!("https://files.pythonhosted.org/packages/{at}"), &to, Some(sum))? }
    }
    if !main.is_file() || old {
        let newest = || -> Res<()> {
            let b = crate::site::picture("https://pypi.org/pypi/gallery-dl/json").unwrap_or_default();
            let v: serde_json::Value = serde_json::from_slice(&b).unwrap_or_default();
            let Some(w) = v["urls"].as_array().into_iter().flatten().find(|u| u["filename"].as_str().is_some_and(|n| n.ends_with("py3-none-any.whl"))) else { return fail(NETWORK, "gallery-dl could not be found") };
            let new = own.join("wheels/new.whl");
            fetch(w["url"].as_str().unwrap_or(""), &new, w["digests"]["sha256"].as_str())?;
            Ok(crate::deliver::rename(&new, &main)?)
        };
        newest().or_else(|f| if main.is_file() { Ok(()) } else { Err(f) })?;
    }
    Ok(())
}

pub fn ffmpeg() -> bool {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|d| d.join(name).is_file())
}

/// Makes sure that videos work here, and says so if that takes a moment.
pub fn prepare() -> Res<()> {
    let Some(own) = own() else { return fail(DISK, "No home folder to keep yt-dlp in") };
    let phone = cfg!(target_os = "android");
    let mine = own.join(if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" });
    // Sites change every few weeks, and it keeps up with them. One that came with the system is the system's business.
    let old = fs::metadata(&mine).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(5 * 86400)));
    if ytdlp().is_some() && !old {
        return Ok(());
    }
    let _busy = Busy::new();
    fs::create_dir_all(&own)?;
    // Two downloads may both want it.
    let lock = fs::File::create(own.join(".lock"))?;
    let _ = lock.lock();
    let base = own.join("python");
    if phone && !base.join("ready").is_file() {
        let Some((cpu, sum)) = PYTHON.iter().find(|p| p.0 == std::env::consts::ARCH) else { return fail(USAGE, "Videos need a phone with a 64-bit processor") };
        python(&own, &base, cpu, sum)?;
    }
    let old = fs::metadata(&mine).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(5 * 86400)));
    if !mine.is_file() && (phone || ytdlp().is_none()) || old {
        let name = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("android", _) => "yt-dlp",
            ("windows", "aarch64") => "yt-dlp_arm64.exe",
            ("windows", "x86") => "yt-dlp_x86.exe",
            ("windows", _) => "yt-dlp.exe",
            ("macos", _) => "yt-dlp_macos",
            ("linux", "x86_64") if !Path::new("/etc/alpine-release").exists() => "yt-dlp_linux",
            ("linux", "aarch64") if !Path::new("/etc/alpine-release").exists() => "yt-dlp_linux_aarch64",
            ("linux", "x86_64") => "yt-dlp_musllinux",
            ("linux", "aarch64") => "yt-dlp_musllinux_aarch64",
            _ => "yt-dlp", // needs Python, which such systems have or can get
        };
        let new = own.join("yt-dlp.new");
        match fetch(&format!("{YTDLP}{name}"), &new, None) {
            Ok(()) => {
                #[cfg(unix)]
                fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
                crate::deliver::rename(&new, &mine)?;
                let _ = fs::File::options().append(true).open(&mine).and_then(|f| f.set_modified(std::time::SystemTime::now()));
            }
            Err(_) if mine.is_file() => {} // the old one may still do
            Err(f) => return Err(f),
        }
    }
    Ok(())
}

fn fetch(url: &str, to: &Path, sum: Option<&str>) -> Res<()> {
    let _ = fs::remove_file(to);
    let o = Opts { out: Some(to.into()), sha256: sum.map(String::from), raw: true, quiet: true, ..Default::default() };
    let r = crate::get(&Arc::new(Net::new(vec![], &[])), url, &o);
    GOT[1].store(0, SeqCst);
    GOT[0].fetch_add(fs::metadata(to).map_or(0, |m| m.len()), SeqCst);
    r
}

fn python(own: &Path, base: &Path, cpu: &str, sum: &str) -> Res<()> {
    let pack = own.join("python.tar.gz");
    fetch(&format!("https://www.python.org/ftp/python/3.14.11/python-3.14.11-{cpu}-linux-android.tar.gz"), &pack, Some(sum))?;
    let work = own.join("python.new");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let ok = Command::new("tar").arg("-xzf").arg(&pack).arg("-C").arg(&work).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let _ = fs::remove_file(&pack);
    let lib = work.join("prefix/lib");
    if !ok || !lib.join("libpython3.14.so").is_file() {
        let _ = fs::remove_dir_all(&work);
        return fail(DISK, "There is not enough room to get ready for videos");
    }
    // Two thirds of it is of no use to anyone here.
    for d in ["test", "ensurepip", "idlelib", "tkinter", "turtledemo", "pydoc_data", "lib2to3"] {
        let _ = fs::remove_dir_all(lib.join("python3.14").join(d));
    }
    let _ = fs::remove_dir_all(work.join("prefix/include"));
    // Whom this phone trusts, in the one file that Python wants.
    let mut trust = vec![];
    for d in ["/apex/com.android.conscrypt/cacerts", "/system/etc/security/cacerts"] {
        for f in fs::read_dir(d).into_iter().flatten().flatten() {
            trust.extend(fs::read(f.path()).unwrap_or_default());
            trust.push(b'\n');
        }
        if !trust.is_empty() { break }
    }
    fs::write(work.join("prefix/certs.pem"), trust)?;
    fs::write(work.join("prefix/ready"), "")?;
    let _ = fs::remove_dir_all(base);
    fs::rename(work.join("prefix"), base)?;
    let _ = fs::remove_dir_all(&work);
    Ok(())
}

/// Android does not run programs that were downloaded, but it lets a program open libraries.
/// Python is a library, and we are a program. Never returns.
pub fn python_main(args: &[String]) -> ! {
    #[cfg(target_os = "android")]
    {
        use std::ffi::{CString, c_char, c_int, c_void};
        unsafe extern "C" {
            fn dlopen(name: *const c_char, how: c_int) -> *mut c_void;
            fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
        }
        let lib = std::env::var("PYTHONHOME").unwrap_or_default() + "/lib/libpython3.14.so";
        // Without a path to itself it takes us for an app, and then what it prints goes to the system's log.
        let me = std::env::current_exe().unwrap_or_default().to_string_lossy().into_owned();
        let all: Vec<CString> = std::iter::once(me.as_str()).chain(args.iter().map(String::as_str)).filter_map(|a| CString::new(a).ok()).collect();
        let mut list: Vec<*mut c_char> = all.iter().map(|a| a.as_ptr() as *mut c_char).chain([std::ptr::null_mut()]).collect();
        // SAFETY: the library is the one we checked and unpacked; Py_BytesMain(int, char**) is part
        // of Python's stable interface, and the arguments outlive it.
        unsafe {
            let h = dlopen(CString::new(lib).unwrap_or_default().as_ptr(), 0x102); // now, for everyone
            let f = if h.is_null() { h } else { dlsym(h, c"Py_BytesMain".as_ptr()) };
            if !f.is_null() {
                let main: extern "C" fn(c_int, *mut *mut c_char) -> c_int = std::mem::transmute(f);
                std::process::exit(main(all.len() as c_int, list.as_mut_ptr()));
            }
        }
    }
    let _ = args;
    eprintln!("ERROR: Python did not start");
    std::process::exit(1)
}
