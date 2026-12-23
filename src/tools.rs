//! yt-dlp knows where a thousand sites keep their videos. Where it is missing we get it once, the
//! first time it is needed, so that the program itself stays small. On a phone it also needs
//! Python: that one comes from python.org, and our own program runs it.
use crate::{Opts, net::Net, ui::Ui, util::*};
use serde_json::json;
use std::{fs, path::{Path, PathBuf}, process::{Command, Stdio}, sync::Arc, time::Duration};

const YTDLP: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/";
/// (kind of processor, checksum) of python-3.14.11-*-linux-android.tar.gz
const PYTHON: [(&str, &str); 2] = [
    ("aarch64", "7d4ee7897a964d7045a4f0938d19491583a5e747165d69ad25dfa038189e8ab4"),
    ("x86_64", "01b813a6500a0408a5294883dec293ccd8aff1c8a906e4701aa097176c4b0cd0"),
];

fn own() -> Option<PathBuf> {
    Some(crate::index::data_dir()?.join("bin"))
}

/// yt-dlp, ready to be given arguments. None: it is not here.
pub fn ytdlp() -> Option<Command> {
    let own = own()?;
    let name = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
    if cfg!(target_os = "android") {
        let base = own.join("python");
        if !own.join(name).is_file() || !base.join("ready").is_file() { return None }
        let mut c = Command::new(std::env::current_exe().ok()?);
        c.arg("--python").arg(own.join(name)).env("PYTHONHOME", &base).env("LD_LIBRARY_PATH", base.join("lib")).env("SSL_CERT_FILE", base.join("certs.pem")).env("PYTHONDONTWRITEBYTECODE", "1");
        return Some(c);
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).chain([own]).map(|d| d.join(name)).find(|p| p.is_file()).map(Command::new)
}

pub fn ffmpeg() -> bool {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|d| d.join(name).is_file())
}

/// Makes sure that videos work here, and says so if that takes a moment.
pub fn prepare(ui: &Ui) -> Res<()> {
    let Some(own) = own() else { return fail(DISK, "No home folder to keep yt-dlp in") };
    let phone = cfg!(target_os = "android");
    let mine = own.join(if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" });
    // Sites change every few weeks, and it keeps up with them. One that came with the system is the system's business.
    let old = fs::metadata(&mine).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(5 * 86400)));
    if ytdlp().is_some() && !old {
        return Ok(());
    }
    fs::create_dir_all(&own)?;
    // Two downloads may both want it.
    let lock = fs::File::create(own.join(".lock"))?;
    let _ = lock.lock();
    let base = own.join("python");
    if phone && !base.join("ready").is_file() {
        let Some((cpu, sum)) = PYTHON.iter().find(|p| p.0 == std::env::consts::ARCH) else { return fail(USAGE, "Videos need a phone with a 64-bit processor") };
        ui.event(json!({"event": "stage", "stage": "Getting ready for videos, just this once"}));
        python(&own, &base, cpu, sum)?;
    }
    let old = fs::metadata(&mine).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(5 * 86400)));
    if !mine.is_file() && (phone || ytdlp().is_none()) || old {
        ui.event(json!({"event": "stage", "stage": "Getting ready for videos, just this once"}));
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
    ui.event(json!({"event": "stage", "stage": ""}));
    Ok(())
}

fn fetch(url: &str, to: &Path, sum: Option<&str>) -> Res<()> {
    let _ = fs::remove_file(to);
    let o = Opts { out: Some(to.into()), sha256: sum.map(String::from), raw: true, quiet: true, ..Default::default() };
    crate::get(&Arc::new(Net::new(vec![], &[])), url, &o)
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
        let all: Vec<CString> = std::iter::once("python3").chain(args.iter().map(String::as_str)).filter_map(|a| CString::new(a).ok()).collect();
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
