//! The icon near the clock: what is going on, and a menu for the things one does without opening the window.
//! Linux is asked over D-Bus, Windows and the Mac through their own functions, so nothing has to be installed.
use crate::{app::{self, Shared, act}, util::*};
use serde_json::Value;
use std::sync::OnceLock;

/// The app it belongs to, and the address of its page.
static APP: OnceLock<(Shared, String)> = OnceLock::new();

const OPEN: i32 = 1;
const PAUSE: i32 = 2;
const RESUME: i32 = 3;
const FOLDER: i32 = 4;
const QUIT: i32 = 5;
const NEWS: i32 = 6;

/// One line of the menu. Without a text it is a dividing line.
#[derive(Clone, PartialEq, Debug)]
struct Row {
    id: i32,
    text: String,
    on: bool,
}

/// How many are downloading, and how fast.
fn going(q: &Shared) -> (usize, u64) {
    let g = q.lock().unwrap();
    let all = g.items.iter().filter(|i| i["state"] == "active");
    all.fold((0, 0), |(n, s), i| (n + 1, s + i["bytes_per_second"].as_f64().unwrap_or(0.0) as u64))
}

fn rows(q: &Shared) -> Vec<Row> {
    let (n, _) = going(q);
    let g = q.lock().unwrap();
    let any = |states: &[&str]| g.items.iter().any(|i| i["url"] != "" && i["state"].as_str().is_some_and(|s| states.contains(&s)));
    let row = |id, text: &str, on| Row { id, text: app::word(&g.settings, text), on };
    let line = |id| Row { id, text: String::new(), on: false };
    let mut all = if n > 0 { vec![Row { id: NEWS, text: app::word(&g.settings, "{0} downloading").replace("{0}", &n.to_string()), on: false }, line(10)] } else { vec![] };
    all.extend([
        row(OPEN, "Open Superfetcher", true),
        row(FOLDER, "Open the downloads folder", true),
        line(11),
        row(PAUSE, "Pause all", any(&["active", "waiting"])),
        row(RESUME, "Resume all", any(&["paused"])),
        line(12),
        row(QUIT, "Quit", true),
    ]);
    all
}

/// What it says when the mouse rests on it.
fn tip(q: &Shared) -> String {
    match going(q) {
        (0, _) => "Superfetcher".into(),
        (n, speed) => {
            let g = q.lock().unwrap();
            format!("{} · {}/s", app::word(&g.settings, "{0} downloading").replace("{0}", &n.to_string()), crate::ui::size(speed))
        }
    }
}

/// Never on the thread that shows the menu, as quitting waits for the downloads to save.
fn pressed(id: i32) {
    let Some((q, url)) = APP.get() else { return };
    std::thread::spawn(move || match id {
        OPEN => app::window(url),
        FOLDER => {
            let dir = q.lock().unwrap().settings["dir"].as_str().unwrap_or("").to_string();
            app::open(&dir);
        }
        PAUSE | RESUME => {
            let (from, to): (&[&str], _) = if id == PAUSE { (&["active", "waiting"], "pause") } else { (&["paused"], "resume") };
            let mut g = q.lock().unwrap();
            let ids: Vec<u64> = g.items.iter().filter(|i| i["url"] != "" && i["state"].as_str().is_some_and(|s| from.contains(&s))).filter_map(|i| i["id"].as_u64()).collect();
            ids.into_iter().for_each(|id| act(&mut g, Some(id), to));
        }
        QUIT => app::quit(q),
        _ => {}
    });
}

fn silent() -> bool {
    std::env::var_os("SUPERFETCHER_SILENT").is_some()
}

/// When the app starts. A computer without a place for it simply shows none.
pub fn begin(q: &Shared, url: &str) {
    if !silent() && APP.set((q.clone(), url.into())).is_ok() && q.lock().unwrap().settings["tray"] != false {
        std::thread::spawn(here::start);
    }
}

pub fn turn(q: &Shared, on: bool) -> Res<()> {
    if APP.get().is_some() {
        here::stop();
        if on {
            here::start()?;
        }
    }
    let mut g = q.lock().unwrap();
    g.settings["tray"] = Value::Bool(on);
    g.save();
    Ok(())
}

/// Before the program ends.
pub fn stop() {
    here::stop();
}

/// A message next to the icon. Only Windows needs it; the others have a program for that.
#[cfg(windows)]
pub fn tell(title: &str, text: &str) {
    here::tell(title, text);
}

/// The Mac lets only the first thread draw. Comes back when there is no desktop.
#[cfg(target_os = "macos")]
pub fn stay() {
    if !silent() {
        here::stay();
    }
}

/// The picture as red, green, blue and alpha, `64 / by` to a side.
#[cfg(any(target_os = "linux", windows, test))]
fn picture(by: usize) -> Vec<[u8; 4]> {
    use std::io::Read;
    const PNG: &[u8] = include_bytes!("../ui/tray.png");
    // Our own file: one piece of data, and no line refers to the one above it.
    let len = u32::from_be_bytes([PNG[33], PNG[34], PNG[35], PNG[36]]) as usize;
    let mut raw = vec![];
    if flate2::read::ZlibDecoder::new(&PNG[41..41 + len]).read_to_end(&mut raw).is_err() || raw.len() != 64 * 257 {
        return vec![];
    }
    let dot = |x: usize, y: usize| -> [u32; 4] { std::array::from_fn(|c| raw[y * 257 + 1 + x * 4 + c] as u32) };
    let side = 64 / by;
    (0..side * side).map(|n| {
        let mut sum = [0u32; 4];
        for k in 0..by * by {
            let d = dot(n % side * by + k % by, n / side * by + k / by);
            (0..3).for_each(|c| sum[c] += d[c] * d[3]); // clear dots have no colour
            sum[3] += d[3];
        }
        let a = sum[3].max(1);
        [(sum[0] / a) as u8, (sum[1] / a) as u8, (sum[2] / a) as u8, (sum[3] / (by * by) as u32) as u8]
    }).collect()
}

#[cfg(test)]
#[test]
fn has_a_picture() {
    let (big, small) = (picture(1), picture(2));
    assert_eq!((big.len(), small.len()), (4096, 1024));
    assert!(big.iter().any(|d| d[3] == 255) && small[0][3] == 0);
}

/// StatusNotifierItem and dbusmenu, which every Linux desktop with such icons speaks.
#[cfg(target_os = "linux")]
mod here {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        os::{linux::net::SocketAddrExt, unix::{fs::MetadataExt, net::{SocketAddr, UnixStream}}},
        sync::{Arc, Mutex},
        thread,
        time::Duration,
    };

    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    const ITEM: &str = "org.kde.StatusNotifierItem";
    const MENU: &str = "com.canonical.dbusmenu";
    const BUS: &str = "org.freedesktop.DBus";

    /// The line that is open, for ending it.
    static LINE: Mutex<Option<Arc<Line>>> = Mutex::new(None);

    struct Line {
        to: Mutex<(UnixStream, u32)>,
    }

    /// Writes values the way D-Bus wants them, each at a multiple of its size.
    #[derive(Default)]
    struct Out(Vec<u8>);
    impl Out {
        fn pad(&mut self, n: usize) { self.0.resize(self.0.len().next_multiple_of(n), 0) }
        fn u(&mut self, v: u32) { self.pad(4); self.0.extend(v.to_le_bytes()) }
        fn s(&mut self, v: &str) { self.u(v.len() as u32); self.0.extend(v.as_bytes()); self.0.push(0) }
        fn g(&mut self, v: &str) { self.0.push(v.len() as u8); self.0.extend(v.as_bytes()); self.0.push(0) }
        fn list(&mut self, align: usize, f: impl FnOnce(&mut Out)) {
            self.u(0);
            let at = self.0.len();
            self.pad(align);
            let from = self.0.len();
            f(self);
            let len = (self.0.len() - from) as u32;
            self.0[at - 4..at].copy_from_slice(&len.to_le_bytes());
        }
        fn any(&mut self, v: &Any) {
            match v {
                Any::S(s) => { self.g("s"); self.s(s) }
                Any::O(s) => { self.g("o"); self.s(s) }
                Any::B(b) => { self.g("b"); self.u(*b as u32) }
                Any::N(n) => { self.g("i"); self.u(*n as u32) }
                Any::U(n) => { self.g("u"); self.u(*n) }
                Any::Icon(on) => { self.g("a(iiay)"); self.icon(*on) }
                Any::Tip(t) => { self.g("(sa(iiay)ss)"); self.pad(8); self.s(""); self.icon(false); self.s(t); self.s("") }
            }
        }
        fn icon(&mut self, on: bool) {
            self.list(8, |o| for by in [1, 2].into_iter().filter(|_| on) {
                let dots = picture(by);
                o.pad(8);
                (0..2).for_each(|_| o.u(64 / by as u32));
                o.u(dots.len() as u32 * 4);
                dots.iter().for_each(|d| o.0.extend([d[3], d[0], d[1], d[2]]));
            })
        }
        fn all(&mut self, props: &[(&str, Any)]) {
            self.list(8, |o| for (k, v) in props { o.pad(8); o.s(k); o.any(v) })
        }
    }

    enum Any { S(String), O(&'static str), B(bool), N(i32), U(u32), Icon(bool), Tip(String) }

    /// Reads them. Whatever does not fit is None, never a crash.
    struct In<'a>(&'a [u8], usize);
    impl<'a> In<'a> {
        fn take(&mut self, n: usize) -> Option<&'a [u8]> {
            let b = self.0.get(self.1..self.1.checked_add(n)?)?;
            self.1 += n;
            Some(b)
        }
        fn pad(&mut self, n: usize) { self.1 = self.1.next_multiple_of(n) }
        fn u(&mut self) -> Option<u32> { self.pad(4); Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?)) }
        fn text(&mut self, len: usize) -> Option<&'a str> {
            let t = std::str::from_utf8(self.take(len)?).ok();
            self.take(1)?;
            t
        }
        fn s(&mut self) -> Option<&'a str> { let n = self.u()?; self.text(n as usize) }
        fn g(&mut self) -> Option<&'a str> { let n = self.take(1)?[0]; self.text(n as usize) }
        /// A value of any kind that we have no use for.
        fn skip(&mut self) -> Option<()> {
            match self.g()? {
                "s" | "o" => { self.s()?; }
                "y" => { self.take(1)?; }
                "i" | "u" | "b" => { self.u()?; }
                "x" | "t" | "d" => { self.pad(8); self.take(8)?; }
                "v" => self.skip()?,
                _ => return None,
            }
            Some(())
        }
    }

    #[derive(Default)]
    struct Msg { kind: u8, quiet: bool, serial: u32, path: String, member: String, sender: String, answers: u32, body: Vec<u8> }

    fn receive(from: &mut impl Read) -> Option<Msg> {
        let mut h = [0; 16];
        from.read_exact(&mut h).ok()?;
        let n = |at: usize| u32::from_le_bytes(h[at..at + 4].try_into().unwrap()) as usize;
        let (body, fields) = (n(4), n(12));
        if h[0] != b'l' || body > 1 << 20 || fields > 1 << 16 { return None }
        let mut b = vec![0; fields.next_multiple_of(8) + body];
        from.read_exact(&mut b).ok()?;
        let mut m = Msg { kind: h[1], quiet: h[2] & 1 != 0, serial: n(8) as u32, body: b.split_off(fields.next_multiple_of(8)), ..Msg::default() };
        let mut r = In(&b, 0);
        while { r.pad(8); r.1 < fields } {
            match (r.take(1)?[0], r.g()?) {
                (5, "u") => m.answers = r.u()?,
                (k, "s" | "o") => {
                    let s = r.s()?.to_string();
                    match k { 1 => m.path = s, 3 => m.member = s, 7 => m.sender = s, _ => {} }
                }
                (_, "g") => { r.g()?; }
                (_, "u") => { r.u()?; }
                _ => return None,
            }
        }
        Some(m)
    }

    impl Line {
        /// `fields`: 1 path, 2 interface, 3 member, 4 error, 6 to whom.
        fn send(&self, kind: u8, fields: &[(u8, &str)], answers: Option<u32>, sig: &str, body: Out) -> Option<u32> {
            let mut g = self.to.lock().unwrap();
            g.1 += 1;
            let mut o = Out(vec![b'l', kind, 0, 1]);
            o.u(body.0.len() as u32);
            o.u(g.1);
            o.list(8, |o| {
                for (k, v) in fields {
                    o.pad(8);
                    o.0.push(*k);
                    o.g(if *k == 1 { "o" } else { "s" });
                    o.s(v);
                }
                if let Some(n) = answers { o.pad(8); o.0.push(5); o.g("u"); o.u(n) }
                if !sig.is_empty() { o.pad(8); o.0.push(8); o.g("g"); o.g(sig) }
            });
            o.pad(8);
            o.0.extend(body.0);
            g.0.write_all(&o.0).ok()?;
            Some(g.1)
        }
        fn call(&self, to: &str, path: &str, face: &str, member: &str, text: &str) -> Option<u32> {
            let mut b = Out::default();
            if !text.is_empty() { b.s(text) }
            // The only one with a second value.
            if member == "RequestName" { b.u(4) }
            self.send(1, &[(1, path), (2, face), (3, member), (6, to)], None, if member == "RequestName" { "su" } else if text.is_empty() { "" } else { "s" }, b)
        }
        fn bus(&self, member: &str, text: &str) -> Option<u32> { self.call(BUS, "/org/freedesktop/DBus", BUS, member, text) }
        fn register(&self) { self.call(WATCHER, "/StatusNotifierWatcher", WATCHER, "RegisterStatusNotifierItem", &name()); }
    }

    fn name() -> String { format!("{ITEM}-{}-1", std::process::id()) }

    fn connect() -> Option<UnixStream> {
        let given = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
        let one = |a: &str| {
            let part = |k: &str| a.strip_prefix("unix:")?.split(',').find_map(|p| p.strip_prefix(k)).map(percent_decode);
            match (part("path="), part("abstract=")) {
                (Some(p), _) => UnixStream::connect(p).ok(),
                (_, Some(n)) => UnixStream::connect_addr(&SocketAddr::from_abstract_name(n).ok()?).ok(),
                _ => None,
            }
        };
        given.split(';').find_map(one).or_else(|| UnixStream::connect(std::path::Path::new(&std::env::var_os("XDG_RUNTIME_DIR")?).join("bus")).ok().filter(|_| given.is_empty()))
    }

    /// Says hello. Answers the open line and whether this desktop has a place for icons right now.
    fn open() -> Option<(Arc<Line>, BufReader<UnixStream>, bool)> {
        let mut c = connect()?;
        c.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        c.set_write_timeout(Some(Duration::from_secs(3))).ok()?;
        let me = std::fs::metadata("/proc/self").ok()?.uid().to_string();
        c.write_all(format!("\0AUTH EXTERNAL {}\r\n", hex(me.as_bytes())).as_bytes()).ok()?;
        let (mut r, mut said) = (BufReader::new(c.try_clone().ok()?), String::new());
        r.read_line(&mut said).ok()?;
        if !said.starts_with("OK") { return None }
        c.write_all(b"BEGIN\r\n").ok()?;
        let line = Arc::new(Line { to: Mutex::new((c, 0)) });
        line.bus("Hello", "")?;
        line.bus("RequestName", &name())?;
        // A desktop's bar may start later than we do, or again.
        line.bus("AddMatch", &format!("type='signal',sender='{BUS}',member='NameOwnerChanged',arg0='{WATCHER}'"))?;
        let ask = line.bus("NameHasOwner", WATCHER)?;
        let place = loop {
            let m = receive(&mut r)?;
            if m.answers == ask { break m.kind == 2 && In(&m.body, 0).u() == Some(1) }
        };
        line.to.lock().unwrap().0.set_read_timeout(None).ok()?;
        Some((line, r, place))
    }

    pub fn start() -> Res<()> {
        let Some((line, mut r, place)) = open() else { return fail(USAGE, "This needs a desktop") };
        let Some((q, _)) = APP.get() else { return Ok(()) };
        let old = LINE.lock().unwrap().replace(line.clone());
        if let Some(old) = old { old.end() }
        line.register();
        let shown = Arc::new(Mutex::new((1u32, rows(q), tip(q))));
        let (l, s) = (line.clone(), shown.clone());
        thread::spawn(move || {
            while let Some(m) = receive(&mut r) {
                if m.kind == 4 && m.member == "NameOwnerChanged" && m.sender == BUS {
                    let mut b = In(&m.body, 0);
                    if let (Some(WATCHER), Some(_), Some(new)) = (b.s(), b.s(), b.s()) && !new.is_empty() { l.register() }
                }
                if m.kind == 1 { answer(&l, &m, &s) }
            }
            l.end();
        });
        let l = line;
        thread::spawn(move || loop {
            thread::sleep(Duration::from_secs(1));
            let new = (rows(q), tip(q));
            let mut g = shown.lock().unwrap();
            if g.1 != new.0 {
                g.0 += 1;
                g.1 = new.0;
                let mut b = Out::default();
                b.u(g.0);
                b.u(0);
                l.send(4, &[(1, "/Menu"), (2, MENU), (3, "LayoutUpdated")], None, "ui", b);
            }
            let tipped = g.2 != new.1;
            g.2 = new.1;
            drop(g);
            if tipped { l.send(4, &[(1, "/StatusNotifierItem"), (2, ITEM), (3, "NewToolTip")], None, "", Out::default()); }
            // Ended, by us or by the bus.
            if !LINE.lock().unwrap().as_ref().is_some_and(|x| Arc::ptr_eq(x, &l)) { return }
        });
        if place { Ok(()) } else { fail(USAGE, "This desktop has no place for such icons. On GNOME, the extension AppIndicator adds one") }
    }

    impl Line {
        fn end(self: &Arc<Self>) {
            let _ = self.to.lock().unwrap().0.shutdown(std::net::Shutdown::Both);
            let mut g = LINE.lock().unwrap();
            if g.as_ref().is_some_and(|x| Arc::ptr_eq(x, self)) { *g = None }
        }
    }

    pub fn stop() {
        let l = LINE.lock().unwrap().take();
        if let Some(l) = l { l.end() }
    }

    fn about(tip: &str) -> Vec<(&'static str, Any)> {
        let s = |t: &str| Any::S(t.into());
        vec![("Category", s("ApplicationStatus")), ("Id", s("superfetcher")), ("Title", s("Superfetcher")), ("Status", s("Active")), ("WindowId", Any::N(0)), ("IconThemePath", s("")),
            ("IconName", s("")), ("IconPixmap", Any::Icon(true)), ("OverlayIconName", s("")), ("OverlayIconPixmap", Any::Icon(false)), ("AttentionIconName", s("")), ("AttentionIconPixmap", Any::Icon(false)),
            ("AttentionMovieName", s("")), ("ToolTip", Any::Tip(tip.into())), ("ItemIsMenu", Any::B(false)), ("Menu", Any::O("/Menu"))]
    }

    fn line_of(r: Option<&Row>) -> Vec<(&'static str, Any)> {
        match r {
            None => vec![("children-display", Any::S("submenu".into()))],
            Some(r) if r.text.is_empty() => vec![("type", Any::S("separator".into()))],
            // An underscore would mark the next letter.
            Some(r) => vec![("label", Any::S(r.text.replace('_', "__"))), ("enabled", Any::B(r.on)), ("visible", Any::B(true))],
        }
    }

    fn answer(l: &Line, m: &Msg, shown: &Mutex<(u32, Vec<Row>, String)>) {
        let (rev, rows, tip) = shown.lock().unwrap().clone();
        let menu = m.path == "/Menu";
        let props = || if menu { vec![("Version", Any::U(3)), ("TextDirection", Any::S("ltr".into())), ("Status", Any::S("normal".into()))] } else { about(&tip) };
        let row = |id: i32| rows.iter().find(|r| r.id == id);
        let (mut b, mut o) = (In(&m.body, 0), Out::default());
        let click = |id: i32| if row(id).is_some_and(|r| r.on) { pressed(id) };
        let sig = (|| Some(match m.member.as_str() {
            "GetAll" => { o.all(&props()); "a{sv}" }
            "Get" => {
                b.s()?;
                let k = b.s()?;
                o.any(&props().into_iter().find(|p| p.0 == k)?.1);
                "v"
            }
            "Introspect" => { o.s(if menu { ABOUT_MENU } else { ABOUT_ITEM }); "s" }
            "Ping" | "ContextMenu" | "Scroll" => "",
            "Activate" | "SecondaryActivate" if !menu => { pressed(OPEN); "" }
            "GetLayout" if menu => {
                let (id, deep) = (b.u()? as i32, b.u()? as i32);
                let one = |o: &mut Out, id: i32, r: Option<&Row>| { o.pad(8); o.u(id as u32); o.all(&line_of(r)) };
                o.u(rev);
                one(&mut o, id, if id == 0 { None } else { Some(row(id)?) });
                o.list(1, |o| for r in rows.iter().filter(|_| id == 0 && deep != 0) {
                    o.g("(ia{sv}av)");
                    one(o, r.id, Some(r));
                    o.list(1, |_| {});
                });
                "u(ia{sv}av)"
            }
            "GetGroupProperties" if menu => {
                let n = b.u()? / 4;
                let ids: Vec<i32> = (0..n).map_while(|_| b.u().map(|v| v as i32)).collect();
                o.list(8, |o| for r in rows.iter().filter(|r| ids.is_empty() || ids.contains(&r.id)) { o.pad(8); o.u(r.id as u32); o.all(&line_of(Some(r))) });
                "a(ia{sv})"
            }
            "GetProperty" if menu => {
                let (id, k) = (b.u()? as i32, b.s()?);
                o.any(&line_of(row(id)).into_iter().find(|p| p.0 == k)?.1);
                "v"
            }
            "Event" if menu => {
                let (id, what) = (b.u()? as i32, b.s()?);
                if what == "clicked" { click(id) }
                ""
            }
            "EventGroup" if menu => {
                let end = b.u()? as usize;
                b.pad(8);
                let end = b.1 + end;
                while b.1 < end {
                    b.pad(8);
                    let (id, what) = (b.u()? as i32, b.s()?);
                    b.skip()?;
                    b.u()?;
                    if what == "clicked" { click(id) }
                }
                o.list(4, |_| {});
                "ai"
            }
            "AboutToShow" if menu => { o.u(0); "b" }
            "AboutToShowGroup" if menu => { o.list(4, |_| {}); o.list(4, |_| {}); "aiai" }
            _ => return None,
        }))();
        if m.quiet { return }
        match sig {
            Some(s) => l.send(2, &[(6, &m.sender)], Some(m.serial), s, o),
            None => l.send(3, &[(4, "org.freedesktop.DBus.Error.UnknownMethod"), (6, &m.sender)], Some(m.serial), "", Out::default()),
        };
    }

    const ABOUT_ITEM: &str = r#"<node><interface name="org.kde.StatusNotifierItem"><method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method><method name="SecondaryActivate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method><method name="ContextMenu"><arg type="i" direction="in"/><arg type="i" direction="in"/></method><method name="Scroll"><arg type="i" direction="in"/><arg type="s" direction="in"/></method><property name="Category" type="s" access="read"/><property name="Id" type="s" access="read"/><property name="Title" type="s" access="read"/><property name="Status" type="s" access="read"/><property name="WindowId" type="i" access="read"/><property name="IconName" type="s" access="read"/><property name="IconThemePath" type="s" access="read"/><property name="IconPixmap" type="a(iiay)" access="read"/><property name="OverlayIconName" type="s" access="read"/><property name="OverlayIconPixmap" type="a(iiay)" access="read"/><property name="AttentionIconName" type="s" access="read"/><property name="AttentionIconPixmap" type="a(iiay)" access="read"/><property name="AttentionMovieName" type="s" access="read"/><property name="ToolTip" type="(sa(iiay)ss)" access="read"/><property name="ItemIsMenu" type="b" access="read"/><property name="Menu" type="o" access="read"/><signal name="NewToolTip"/></interface></node>"#;
    const ABOUT_MENU: &str = r#"<node><interface name="com.canonical.dbusmenu"><method name="GetLayout"><arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="as" direction="in"/><arg type="u" direction="out"/><arg type="(ia{sv}av)" direction="out"/></method><method name="GetGroupProperties"><arg type="ai" direction="in"/><arg type="as" direction="in"/><arg type="a(ia{sv})" direction="out"/></method><method name="GetProperty"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method><method name="Event"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/><arg type="u" direction="in"/></method><method name="EventGroup"><arg type="a(isvu)" direction="in"/><arg type="ai" direction="out"/></method><method name="AboutToShow"><arg type="i" direction="in"/><arg type="b" direction="out"/></method><method name="AboutToShowGroup"><arg type="ai" direction="in"/><arg type="ai" direction="out"/><arg type="ai" direction="out"/></method><property name="Version" type="u" access="read"/><property name="TextDirection" type="s" access="read"/><property name="Status" type="s" access="read"/><signal name="LayoutUpdated"><arg type="u"/><arg type="i"/></signal></interface></node>"#;
}

#[cfg(windows)]
mod here {
    use super::*;
    use std::{ffi::c_void, ptr::null_mut, sync::{Mutex, atomic::{AtomicPtr, AtomicU32, Ordering::SeqCst}, mpsc}, thread, time::Duration};

    type P = *mut c_void;

    #[repr(C)]
    struct Class { style: u32, proc: unsafe extern "system" fn(P, u32, usize, isize) -> isize, extra: i32, more: i32, module: P, icon: P, cursor: P, back: P, menu: *const u16, name: *const u16 }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Msg { window: P, message: u32, w: usize, l: isize, time: u32, x: i32, y: i32 }
    #[repr(C)]
    struct Note { size: u32, window: P, id: u32, flags: u32, message: u32, icon: P, tip: [u16; 128], state: u32, mask: u32, info: [u16; 256], version: u32, title: [u16; 64], kind: u32, guid: [u32; 4], balloon: P }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassW(c: *const Class) -> u16;
        fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: P, menu: P, module: P, more: P) -> P;
        fn DefWindowProcW(window: P, message: u32, w: usize, l: isize) -> isize;
        fn GetMessageW(m: *mut Msg, window: P, from: u32, to: u32) -> i32;
        fn DispatchMessageW(m: *const Msg) -> isize;
        fn RegisterWindowMessageW(name: *const u16) -> u32;
        fn SetTimer(window: P, id: usize, ms: u32, f: P) -> usize;
        fn CreateIcon(module: P, w: i32, h: i32, planes: u8, bits: u8, and: *const u8, xor: *const u8) -> P;
        fn CreatePopupMenu() -> P;
        fn AppendMenuW(menu: P, flags: u32, id: usize, text: *const u16) -> i32;
        fn TrackPopupMenu(menu: P, flags: u32, x: i32, y: i32, zero: i32, window: P, r: P) -> i32;
        fn DestroyMenu(menu: P) -> i32;
        fn SetForegroundWindow(window: P) -> i32;
        fn PostMessageW(window: P, message: u32, w: usize, l: isize) -> i32;
        fn GetCursorPos(at: *mut [i32; 2]) -> i32;
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn Shell_NotifyIconW(what: u32, n: *mut Note) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> P;
    }

    static WINDOW: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
    static ICON: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
    /// What the taskbar calls out when it starts again.
    static AGAIN: AtomicU32 = AtomicU32::new(0);
    static SHOWN: Mutex<Option<String>> = Mutex::new(None);

    const ADD: u32 = 0;
    const CHANGE: u32 = 1;
    const DELETE: u32 = 2;
    const CALL: u32 = 0x8001;

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }
    fn put(to: &mut [u16], s: &str) {
        let room = to.len() - 1;
        to.iter_mut().zip(s.encode_utf16().take(room)).for_each(|(a, b)| *a = b);
    }

    fn note(what: u32, tip: &str, news: Option<(&str, &str)>) -> bool {
        let window = WINDOW.load(SeqCst);
        if window.is_null() { return false }
        let mut n = Note { size: size_of::<Note>() as u32, window, id: 1, flags: 1 | 2 | 4, message: CALL, icon: ICON.load(SeqCst), tip: [0; 128], state: 0, mask: 0, info: [0; 256], version: 0, title: [0; 64], kind: 0, guid: [0; 4], balloon: null_mut() };
        put(&mut n.tip, tip);
        if let Some((title, text)) = news {
            n.flags |= 0x10;
            put(&mut n.title, title);
            put(&mut n.info, text);
        }
        // SAFETY: the structure is whole, says its own size, and lives through the call.
        unsafe { Shell_NotifyIconW(what, &mut n) != 0 }
    }

    /// Shows it, or shows it again with a new tip.
    fn show() -> bool {
        let Some((q, _)) = APP.get() else { return false };
        let new = tip(q);
        let mut g = SHOWN.lock().unwrap();
        let there = g.is_some();
        if g.as_deref() == Some(&new) { return true }
        let ok = note(if there { CHANGE } else { ADD }, &new, None);
        if ok { *g = Some(new) }
        ok
    }

    pub fn tell(title: &str, text: &str) {
        let g = SHOWN.lock().unwrap();
        if let Some(t) = g.as_deref() { note(CHANGE, t, Some((title, text))); }
    }

    unsafe extern "system" fn proc(window: P, message: u32, w: usize, l: isize) -> isize {
        match message {
            CALL if l & 0xffff == 0x202 => pressed(OPEN),
            CALL if l & 0xffff == 0x205 => menu(window),
            0x111 => pressed((w & 0xffff) as i32), // chosen in the menu
            0x113 => if SHOWN.lock().unwrap().is_some() { show(); },
            m if m != 0 && m == AGAIN.load(SeqCst) => {
                let had = SHOWN.lock().unwrap().take().is_some();
                if had { show(); }
            }
            // SAFETY: passes on what Windows gave us.
            _ => return unsafe { DefWindowProcW(window, message, w, l) },
        }
        0
    }

    fn menu(window: P) {
        let Some((q, _)) = APP.get() else { return };
        // SAFETY: every text outlives the call that copies it, and the menu is taken down again.
        unsafe {
            let m = CreatePopupMenu();
            for r in rows(q) {
                let flags = if r.text.is_empty() { 0x800 } else if r.on { 0 } else { 1 };
                AppendMenuW(m, flags, r.id as usize, wide(&r.text.replace('&', "&&")).as_ptr());
            }
            let mut at = [0; 2];
            GetCursorPos(&mut at);
            // Otherwise a click elsewhere would not close it.
            SetForegroundWindow(window);
            TrackPopupMenu(m, 2, at[0], at[1], 0, window, null_mut());
            PostMessageW(window, 0, 0, 0);
            DestroyMenu(m);
        }
    }

    /// The window nobody sees, which gets the clicks. Lives as long as the program.
    fn live(ready: mpsc::Sender<()>) {
        let dots: Vec<u8> = picture(2).iter().flat_map(|d| [d[2], d[1], d[0], d[3]]).collect();
        let name = wide("SuperfetcherTray");
        // SAFETY: names and structures live through the calls; the loop runs on the thread that made the window.
        unsafe {
            let module = GetModuleHandleW(null_mut());
            if dots.len() == 32 * 32 * 4 { ICON.store(CreateIcon(module, 32, 32, 1, 32, [0u8; 128].as_ptr(), dots.as_ptr()), SeqCst) }
            AGAIN.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), SeqCst);
            RegisterClassW(&Class { style: 0, proc, extra: 0, more: 0, module, icon: null_mut(), cursor: null_mut(), back: null_mut(), menu: null_mut(), name: name.as_ptr() });
            let window = CreateWindowExW(0, name.as_ptr(), name.as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), module, null_mut());
            WINDOW.store(window, SeqCst);
            let _ = ready.send(());
            if window.is_null() { return }
            SetTimer(window, 1, 2000, null_mut());
            let mut m: Msg = std::mem::zeroed();
            while GetMessageW(&mut m, null_mut(), 0, 0) > 0 { DispatchMessageW(&m); }
        }
    }

    pub fn start() -> Res<()> {
        static ONCE: Mutex<bool> = Mutex::new(false);
        let mut begun = ONCE.lock().unwrap();
        if !*begun {
            *begun = true;
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || live(tx));
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
        // Right after logging in the taskbar may still be busy.
        for _ in 0..5 {
            if show() { return Ok(()) }
            thread::sleep(Duration::from_millis(500));
        }
        fail(USAGE, "Windows did not take the icon")
    }

    pub fn stop() {
        if SHOWN.lock().unwrap().take().is_some() { note(DELETE, "", None); }
    }
}

#[cfg(target_os = "macos")]
mod here {
    use super::*;
    use std::{ffi::{CString, c_char, c_void}, ptr::null_mut, sync::atomic::{AtomicBool, AtomicPtr, Ordering::SeqCst}};

    type Id = *mut c_void;

    #[repr(C)]
    struct Size { w: f64, h: f64 }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Id;
        fn objc_msgSend();
        fn objc_allocateClassPair(above: Id, name: *const c_char, more: usize) -> Id;
        fn objc_registerClassPair(class: Id);
        fn class_addMethod(class: Id, name: Id, f: *const c_void, types: *const c_char) -> i8;
    }
    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGSessionCopyCurrentDictionary() -> Id;
    }

    const PNG: &[u8] = include_bytes!("../ui/tray.png");
    static WANTED: AtomicBool = AtomicBool::new(false);
    static ITEM: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

    fn class(name: &str) -> Id { let n = CString::new(name).unwrap(); unsafe { objc_getClass(n.as_ptr()) } }
    fn sel(name: &str) -> Id { let n = CString::new(name).unwrap(); unsafe { sel_registerName(n.as_ptr()) } }

    /// Calls a method: what comes back, on what, its name, and the arguments with their types.
    macro_rules! tell {
        ($back:ty, $on:expr, $name:expr $(, $t:ty = $v:expr)*) => {{
            let f: unsafe extern "C" fn(Id, Id $(, $t)*) -> $back = std::mem::transmute(objc_msgSend as *const c_void);
            f($on, sel($name) $(, $v)*)
        }};
    }

    fn text(s: &str) -> Id {
        let s = CString::new(s.replace('\0', "")).unwrap();
        // SAFETY: NSString copies it.
        unsafe { tell!(Id, class("NSString"), "stringWithUTF8String:", *const c_char = s.as_ptr()) }
    }

    fn desktop() -> bool {
        // SAFETY: takes nothing and answers null without a desktop.
        unsafe { !CGSessionCopyCurrentDictionary().is_null() }
    }

    /// The first thread does the rest, within a second.
    pub fn start() -> Res<()> {
        if !desktop() { return fail(USAGE, "This needs a desktop") }
        WANTED.store(true, SeqCst);
        Ok(())
    }
    pub fn stop() { WANTED.store(false, SeqCst) }

    extern "C" fn tick(me: Id, _: Id, _: Id) {
        let Some((q, _)) = APP.get() else { return };
        // SAFETY: AppKit calls this on the first thread, the only one that touches the icon.
        unsafe {
            let bar = tell!(Id, class("NSStatusBar"), "systemStatusBar");
            let mut item = ITEM.load(SeqCst);
            match (WANTED.load(SeqCst), item.is_null()) {
                (false, true) => return,
                (false, false) => {
                    tell!((), bar, "removeStatusItem:", Id = item);
                    tell!((), item, "release");
                    ITEM.store(null_mut(), SeqCst);
                    return;
                }
                (true, true) => {
                    item = tell!(Id, bar, "statusItemWithLength:", f64 = -1.0);
                    if item.is_null() { return }
                    tell!(Id, item, "retain");
                    ITEM.store(item, SeqCst);
                    let data = tell!(Id, class("NSData"), "dataWithBytes:length:", *const u8 = PNG.as_ptr(), usize = PNG.len());
                    let image = tell!(Id, tell!(Id, class("NSImage"), "alloc"), "initWithData:", Id = data);
                    tell!((), image, "setSize:", Size = Size { w: 18.0, h: 18.0 });
                    tell!((), tell!(Id, item, "button"), "setImage:", Id = image);
                    let menu = tell!(Id, tell!(Id, class("NSMenu"), "alloc"), "init");
                    tell!((), menu, "setAutoenablesItems:", i8 = 0);
                    tell!((), menu, "setDelegate:", Id = me);
                    tell!((), item, "setMenu:", Id = menu);
                }
                _ => {}
            }
            tell!((), tell!(Id, item, "button"), "setToolTip:", Id = text(&tip(q)));
        }
    }

    /// Just before the menu opens.
    extern "C" fn fill(me: Id, _: Id, menu: Id) {
        let Some((q, _)) = APP.get() else { return };
        // SAFETY: as above; the menu keeps what is added to it.
        unsafe {
            tell!((), menu, "removeAllItems");
            for r in rows(q) {
                if r.text.is_empty() {
                    tell!((), menu, "addItem:", Id = tell!(Id, class("NSMenuItem"), "separatorItem"));
                    continue;
                }
                let i = tell!(Id, tell!(Id, class("NSMenuItem"), "alloc"), "initWithTitle:action:keyEquivalent:", Id = text(&r.text), Id = sel("pressed:"), Id = text(""));
                tell!((), i, "setTarget:", Id = me);
                tell!((), i, "setTag:", isize = r.id as isize);
                tell!((), i, "setEnabled:", i8 = r.on as i8);
                tell!((), menu, "addItem:", Id = i);
                tell!((), i, "release");
            }
        }
    }

    extern "C" fn chosen(_: Id, _: Id, item: Id) {
        // SAFETY: the sender is the menu item, which has a tag.
        pressed(unsafe { tell!(isize, item, "tag") } as i32);
    }

    pub fn stay() {
        if !desktop() { return }
        // SAFETY: called once, on the first thread; the class is complete before it is used.
        unsafe {
            let pool = tell!(Id, class("NSAutoreleasePool"), "new");
            let app = tell!(Id, class("NSApplication"), "sharedApplication");
            // No place in the Dock and no menu of its own.
            tell!(i8, app, "setActivationPolicy:", isize = 1);
            let name = CString::new("SuperfetcherTray").unwrap();
            let c = objc_allocateClassPair(class("NSObject"), name.as_ptr(), 0);
            for (n, f) in [("tick:", tick as extern "C" fn(Id, Id, Id)), ("menuNeedsUpdate:", fill), ("pressed:", chosen)] {
                class_addMethod(c, sel(n), f as *const c_void, c"v@:@".as_ptr());
            }
            objc_registerClassPair(c);
            let me = tell!(Id, c, "new");
            tell!(Id, class("NSTimer"), "scheduledTimerWithTimeInterval:target:selector:userInfo:repeats:", f64 = 1.0, Id = me, Id = sel("tick:"), Id = null_mut(), i8 = 1);
            tell!((), pool, "drain");
            tell!((), app, "run");
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod here {
    use super::*;
    pub fn start() -> Res<()> { fail(USAGE, "There is no place for an icon here") }
    pub fn stop() {}
}
