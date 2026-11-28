//! Interactive test bench. Runs inside a Herdr pane; click (or press the key
//! shown) to fire sparks between the panes of its tab and tune every setting live.
//! `--setup` builds a set of demo tabs with different layouts in the current workspace.
//! The same screen without the pane picker is the settings popup (`herdr-spark settings`).

use crate::config::{defaults, load_value, save_value};
use crate::herdr;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const KEYS: &str = "abcdefgijklmoptuvwy"; // r x z h s n q are commands
const COLORS: &[&str] = &["cyan", "purple", "gold", "green", "red", "white"];
const EASINGS: &[&str] = &["ease-in", "linear", "ease-out"];
const ICONS: &[&str] = &["none", "⚡", "●", "◆", "★", "arrow"];
const ANCHORS: &[&str] = &["label", "middle", "corner", "nearest"];
const NUMS: &[(&str, &str, f64, f64, f64)] = &[
    // key, title, step, min, max
    ("duration", "Duration x", 0.1, 0.2, 5.0),
    ("length", "Snake length", 2.0, 3.0, 60.0),
    ("head", "White head", 0.5, 0.5, 10.0),
    ("lines", "Lines (1|2)", 1.0, 1.0, 2.0),
    ("burst", "Arrival burst x", 0.25, 0.0, 4.0),
    ("flicker", "Flicker", 0.1, 0.0, 1.0),
];

#[derive(Clone)]
enum Act {
    Tab(String),
    Pane(String),
    Again,
    Random,
    Chain,
    AllToMe,
    Clear,
    Num(&'static str, f64),
    Cycle(&'static str, &'static [&'static str]),
    Toggle(&'static str),
    Reset,
    Note,
    Preview,
    Quit,
}

struct Ui {
    me: String,
    tab: String,
    ws: String,
    panes: Vec<(String, String)>, // (id, label)
    tabs: Vec<(String, String)>,
    cfg: Map<String, Value>,
    source: Option<String>,
    last: Option<(String, String)>,
    msg: String,
    buttons: Vec<(i32, i32, i32, Act)>,
    note: Option<String>,
    seed: u64,
    settings_only: bool,
    quit: bool,
}

fn notes_path() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("SPARK_NOTES") {
        return p.into();
    }
    crate::config::config_path().with_file_name("notes.md")
}

impl Ui {
    fn refresh(&mut self) {
        if let Ok(cur) = herdr::call(&["pane", "current", "--current"]) {
            self.tab = cur["pane"]["tab_id"].as_str().unwrap_or("").into();
            self.ws = cur["pane"]["workspace_id"].as_str().unwrap_or("").into();
        }
        if self.settings_only {
            // a popup is not part of the layout: preview on the visible tab underneath
            if let Ok(snap) = herdr::call(&["api", "snapshot"]) {
                let sn = &snap["snapshot"];
                self.tab = sn["focused_tab_id"].as_str().unwrap_or("").into();
                self.ws = sn["focused_workspace_id"].as_str().unwrap_or("").into();
                if let Some(p) = sn["panes"]
                    .as_array()
                    .and_then(|ps| ps.iter().find(|p| p["tab_id"].as_str() == Some(&self.tab)))
                {
                    self.me = p["pane_id"].as_str().unwrap_or("").into();
                }
            }
        }
        let pos: HashMap<String, (i64, i64)> = herdr::call(&["pane", "layout", "--pane", &self.me])
            .map(|l| {
                let l = if l.get("layout").is_some() {
                    l["layout"].clone()
                } else {
                    l
                };
                l["panes"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|p| {
                        (
                            p["pane_id"].as_str().unwrap_or("").to_string(),
                            (
                                p["rect"]["y"].as_i64().unwrap_or(0),
                                p["rect"]["x"].as_i64().unwrap_or(0),
                            ),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Ok(l) = herdr::call(&["pane", "list", "--workspace", &self.ws]) {
            let mut v: Vec<(String, String)> = l["panes"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .filter(|p| p["tab_id"].as_str() == Some(&self.tab))
                .map(|p| {
                    let id = p["pane_id"].as_str().unwrap_or("").to_string();
                    let lab = p["label"]
                        .as_str()
                        .map(String::from)
                        .unwrap_or_else(|| id.clone());
                    (id, lab)
                })
                .collect();
            v.sort_by_key(|(id, _)| pos.get(id).cloned().unwrap_or((0, 0)));
            self.panes = v;
        }
        if let Ok(t) = herdr::call(&["tab", "list", "--workspace", &self.ws]) {
            self.tabs = t["tabs"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|t| {
                    (
                        t["tab_id"].as_str().unwrap_or("").to_string(),
                        t["label"]
                            .as_str()
                            .map(String::from)
                            .unwrap_or_else(|| t["number"].to_string()),
                    )
                })
                .collect();
        }
    }

    fn name(&self, id: &str) -> String {
        self.panes
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, l)| l.clone())
            .unwrap_or_else(|| id.into())
    }

    fn fire(&mut self, a: &str, b: &str) {
        self.last = Some((a.into(), b.into()));
        if let Ok(me) = std::env::current_exe() {
            let _ = Command::new(me)
                .args(["zap", a, b])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        self.msg = format!("spark: {} -> {}", self.name(a), self.name(b));
    }

    fn rand(&mut self, n: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed % n as u64) as usize
    }

    fn save_and_replay(&mut self) {
        let _ = save_value(&self.cfg);
        if let Some((a, b)) = self.last.clone() {
            self.fire(&a, &b);
        }
    }

    fn act(&mut self, a: Act, out: &mut impl Write) {
        match a {
            Act::Tab(t) => {
                let _ = herdr::call(&["tab", "focus", &t]);
            }
            Act::Pane(id) => match self.source.clone() {
                Some(s) if s != id => {
                    self.fire(&s, &id);
                    self.source = None;
                }
                _ => {
                    self.msg = format!("from: {}. Now pick the receiver.", self.name(&id));
                    self.source = Some(id);
                }
            },
            Act::Again => {
                if let Some((a, b)) = self.last.clone() {
                    self.fire(&a, &b);
                }
            }
            Act::Random => {
                if self.panes.len() > 1 {
                    let i = self.rand(self.panes.len());
                    let mut j = self.rand(self.panes.len() - 1);
                    if j >= i {
                        j += 1;
                    }
                    let (a, b) = (self.panes[i].0.clone(), self.panes[j].0.clone());
                    self.fire(&a, &b);
                }
            }
            Act::Chain => {
                if self.panes.len() > 2 {
                    let mut ids: Vec<String> = self.panes.iter().map(|p| p.0.clone()).collect();
                    for i in (1..ids.len()).rev() {
                        let j = self.rand(i + 1);
                        ids.swap(i, j);
                    }
                    let gap = self.cfg["duration"].as_f64().unwrap_or(1.0) * 1.1 + 0.25;
                    for w in ids.windows(2).take(4) {
                        self.fire(&w[0], &w[1]);
                        self.draw(out);
                        std::thread::sleep(Duration::from_secs_f64(gap));
                    }
                }
            }
            Act::AllToMe => {
                let me = self.me.clone();
                let ids: Vec<String> = self
                    .panes
                    .iter()
                    .map(|p| p.0.clone())
                    .filter(|i| *i != me)
                    .collect();
                let gap = self.cfg["duration"].as_f64().unwrap_or(1.0) * 1.1 + 0.2;
                for id in ids {
                    self.fire(&id, &me);
                    self.draw(out);
                    std::thread::sleep(Duration::from_secs_f64(gap));
                }
            }
            Act::Clear => {
                self.source = None;
                self.msg = "selection cleared".into();
            }
            Act::Num(k, d) => {
                let (_, _, _, lo, hi) = *NUMS.iter().find(|n| n.0 == k).unwrap();
                let v = (self.cfg[k].as_f64().unwrap_or(0.0) + d).clamp(lo, hi);
                self.cfg.insert(
                    k.into(),
                    if k == "length" || k == "lines" {
                        json!(v.round() as i64)
                    } else {
                        json!((v * 100.0).round() / 100.0)
                    },
                );
                self.save_and_replay();
            }
            Act::Cycle(k, list) => {
                let cur = self.cfg[k].as_str().unwrap_or("").to_string();
                let i = list
                    .iter()
                    .position(|x| *x == cur)
                    .map(|i| (i + 1) % list.len())
                    .unwrap_or(0);
                self.cfg.insert(k.into(), json!(list[i]));
                self.save_and_replay();
            }
            Act::Toggle(k) => {
                let v = self.cfg[k].as_bool().unwrap_or(true);
                self.cfg.insert(k.into(), json!(!v));
                self.save_and_replay();
            }
            Act::Reset => {
                self.cfg = defaults().as_object().unwrap().clone();
                let _ = save_value(&self.cfg);
                self.msg = "settings reset to defaults".into();
            }
            Act::Preview => {
                if self.panes.len() >= 2 {
                    let (a, b) = (
                        self.panes[0].0.clone(),
                        self.panes[self.panes.len() - 1].0.clone(),
                    );
                    self.fire(&a, &b);
                } else {
                    self.msg = "preview needs a tab with at least two panes".into();
                }
            }
            Act::Quit => self.quit = true,
            Act::Note => {
                self.note = Some(String::new());
            }
        }
    }

    fn draw(&mut self, out: &mut impl Write) {
        let (cols, _rows) = term_size();
        let mut s = String::from("\x1b[?2026h\x1b[H\x1b[2J");
        self.buttons.clear();
        let mut y = 1;
        let put = |s: &mut String, y: i32, x: i32, t: &str, sgr: &str| {
            let room = (cols - x).max(0) as usize; // never wrap past the pane edge
            let t: String = t.chars().take(room).collect();
            s.push_str(&format!("\x1b[{};{}H{}{}\x1b[0m", y, x, sgr, t));
        };
        let btn = |s: &mut String,
                   bs: &mut Vec<(i32, i32, i32, Act)>,
                   y: &mut i32,
                   x: &mut i32,
                   t: &str,
                   a: Act,
                   sgr: &str| {
            let w = t.chars().count() as i32 + 2;
            if *x + w > cols {
                *y += 1;
                *x = 2;
            }
            put(s, *y, *x, &format!("[{t}]"), sgr);
            bs.push((*y, *x, *x + w, a));
            *x += w + 1;
        };
        let mut bs = std::mem::take(&mut self.buttons);
        let mut x;
        if self.settings_only {
            put(&mut s, y, 2, "HERDR SPARK SETTINGS", "\x1b[1;36m");
            y += 1;
            put(
                &mut s,
                y,
                2,
                "every change is saved and previewed right away",
                "\x1b[2m",
            );
            y += 2;
            x = 2;
            btn(
                &mut s,
                &mut bs,
                &mut y,
                &mut x,
                "p preview",
                Act::Preview,
                "\x1b[1;30;46m",
            );
            btn(&mut s, &mut bs, &mut y, &mut x, "q close", Act::Quit, "");
            y += 2;
        } else {
            put(&mut s, y, 2, "HERDR SPARK PLAYGROUND", "\x1b[1;36m");
            y += 1;
            put(
                &mut s,
                y,
                2,
                "click a pane (sender), then another (receiver)",
                "\x1b[2m",
            );
            y += 2;
            put(&mut s, y, 2, "PAGES", "\x1b[1m");
            y += 1;
            x = 2;
            for (id, lab) in self.tabs.clone() {
                let sgr = if id == self.tab { "\x1b[1;30;46m" } else { "" };
                btn(&mut s, &mut bs, &mut y, &mut x, &lab, Act::Tab(id), sgr);
            }
            y += 2;
            put(&mut s, y, 2, "PANES", "\x1b[1m");
            y += 1;
            x = 2;
            for (i, (id, lab)) in self.panes.clone().into_iter().enumerate() {
                let k = KEYS
                    .chars()
                    .nth(i)
                    .map(|c| format!("{c} "))
                    .unwrap_or_default();
                let sgr = if Some(&id) == self.source.as_ref() {
                    "\x1b[1;30;46m"
                } else {
                    ""
                };
                btn(
                    &mut s,
                    &mut bs,
                    &mut y,
                    &mut x,
                    &format!("{k}{lab}"),
                    Act::Pane(id),
                    sgr,
                );
            }
            y += 2;
            x = 2;
            for (t, a) in [
                ("r again", Act::Again),
                ("x random", Act::Random),
                ("z chain", Act::Chain),
                ("h all to me", Act::AllToMe),
                ("s clear", Act::Clear),
            ] {
                btn(&mut s, &mut bs, &mut y, &mut x, t, a, "");
            }
            y += 2;
            put(
                &mut s,
                y,
                2,
                "SETTINGS  (saved to the config file, used by every spark)",
                "\x1b[1m",
            );
            y += 1;
        }
        for (k, title, step, _, _) in NUMS {
            put(&mut s, y, 2, &format!("{title:<16}"), "");
            let mut x = 19;
            btn(
                &mut s,
                &mut bs,
                &mut y,
                &mut x,
                " - ",
                Act::Num(k, -step),
                "",
            );
            let v = &self.cfg[*k];
            put(
                &mut s,
                y,
                x,
                &format!(
                    "{:>5}",
                    if let Some(i) = v.as_i64() {
                        i.to_string()
                    } else {
                        format!("{:.2}", v.as_f64().unwrap_or(0.0))
                    }
                ),
                "\x1b[1m",
            );
            x += 6;
            btn(
                &mut s,
                &mut bs,
                &mut y,
                &mut x,
                " + ",
                Act::Num(k, *step),
                "",
            );
            y += 1;
        }
        for (k, title, list) in [
            ("color", "Color", COLORS),
            ("easing", "Motion", EASINGS),
            ("icon", "Icon", ICONS),
            ("exit", "Leaves from", ANCHORS),
            ("enter", "Enters at", ANCHORS),
        ] {
            put(&mut s, y, 2, &format!("{title:<16}"), "");
            let mut x = 19;
            let cur = self.cfg[k].as_str().unwrap_or("").to_string();
            btn(
                &mut s,
                &mut bs,
                &mut y,
                &mut x,
                &cur,
                Act::Cycle(k, list),
                "",
            );
            y += 1;
        }
        put(&mut s, y, 2, &format!("{:<16}", "Effects"), "");
        let mut x = 19;
        for k in ["wave", "sparks", "dive"] {
            let on = self.cfg[k].as_bool().unwrap_or(true);
            btn(
                &mut s,
                &mut bs,
                &mut y,
                &mut x,
                &format!("{k} {}", if on { "on" } else { "off" }),
                Act::Toggle(k),
                if on { "\x1b[1;30;46m" } else { "\x1b[2m" },
            );
        }
        y += 2;
        x = 2;
        btn(
            &mut s,
            &mut bs,
            &mut y,
            &mut x,
            "reset defaults",
            Act::Reset,
            "",
        );
        btn(
            &mut s,
            &mut bs,
            &mut y,
            &mut x,
            "n write a note",
            Act::Note,
            "",
        );
        y += 2;
        put(&mut s, y, 2, &self.msg.clone(), "\x1b[36m");
        if let Some(n) = &self.note {
            put(
                &mut s,
                y + 1,
                2,
                &format!("note: {n}_  (Enter saves, Esc cancels)"),
                "\x1b[1m",
            );
        }
        if !self.settings_only {
            put(&mut s, y + 3, 2, "q quit", "\x1b[2m");
        }
        put(
            &mut s,
            y + 4,
            2,
            &format!("config: {}", short_path(&crate::config::config_path())),
            "\x1b[2m",
        );
        put(
            &mut s,
            y + 5,
            2,
            &format!("notes:  {}", short_path(&notes_path())),
            "\x1b[2m",
        );
        s.push_str("\x1b[?2026l");
        self.buttons = bs;
        let _ = out.write_all(s.as_bytes());
        let _ = out.flush();
    }

    fn save_note(&mut self, text: &str) {
        let p = notes_path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
        {
            let last = self
                .last
                .as_ref()
                .map(|(a, b)| format!("{} -> {}", self.name(a), self.name(b)))
                .unwrap_or("-".into());
            let ts = Command::new("date")
                .arg("+%F %T")
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            let _ = writeln!(
                f,
                "- {ts} | {text} | last: {last} | config: {}",
                Value::Object(self.cfg.clone())
            );
        }
        self.msg = "note saved".into();
    }
}

fn short_path(p: &std::path::Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    p.display().to_string().replacen(&home, "~", 1)
}

fn term_size() -> (i32, i32) {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    unsafe { libc::ioctl(1, libc::TIOCGWINSZ, &mut ws) };
    (ws.ws_col.max(40) as i32, ws.ws_row.max(10) as i32)
}

struct Raw(libc::termios);
impl Raw {
    fn enter() -> Raw {
        let mut t: libc::termios = unsafe { std::mem::zeroed() };
        unsafe { libc::tcgetattr(0, &mut t) };
        let orig = t;
        unsafe {
            libc::cfmakeraw(&mut t);
            libc::tcsetattr(0, libc::TCSANOW, &t)
        };
        print!("\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h");
        let _ = std::io::stdout().flush();
        Raw(orig)
    }
}
impl Drop for Raw {
    fn drop(&mut self) {
        print!("\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l");
        let _ = std::io::stdout().flush();
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &self.0) };
    }
}

fn read_input(timeout_ms: i32) -> Vec<u8> {
    let mut pfd = libc::pollfd {
        fd: 0,
        events: libc::POLLIN,
        revents: 0,
    };
    if unsafe { libc::poll(&mut pfd, 1, timeout_ms) } <= 0 {
        return vec![];
    }
    let mut buf = [0u8; 256];
    match std::io::stdin().read(&mut buf) {
        Ok(n) => buf[..n].to_vec(),
        Err(_) => vec![],
    }
}

pub fn run(args: &[String], settings_only: bool) -> Result<(), String> {
    if args.iter().any(|a| a == "--setup") {
        return setup();
    }
    // Popups get no HERDR_PANE_ID; the settings screen finds the visible tab itself.
    let me = match std::env::var("HERDR_PANE_ID") {
        Ok(p) => p,
        Err(_) if settings_only => String::new(),
        Err(_) => return Err("run the playground inside a Herdr pane".to_string()),
    };
    let mut ui = Ui {
        me,
        tab: String::new(),
        ws: String::new(),
        panes: vec![],
        tabs: vec![],
        cfg: load_value(),
        source: None,
        last: None,
        msg: if settings_only {
            "Press p to preview the spark on the tab behind this popup.".into()
        } else {
            "Click a pane (sender), then another (receiver).".into()
        },
        buttons: vec![],
        note: None,
        seed: 0x2545F4914F6CDD1D,
        settings_only,
        quit: false,
    };
    ui.refresh();
    let _raw = Raw::enter();
    let mut out = std::io::stdout();
    let mut last_refresh = Instant::now();
    loop {
        ui.draw(&mut out);
        let inp = read_input(500);
        if last_refresh.elapsed() > Duration::from_secs(3) {
            ui.refresh();
            last_refresh = Instant::now();
        }
        if inp.is_empty() {
            continue;
        }
        if let Some(mut n) = ui.note.take() {
            let s = String::from_utf8_lossy(&inp).to_string();
            if s.starts_with('\x1b') {
                continue;
            }
            let mut done = false;
            for c in s.chars() {
                match c {
                    '\r' | '\n' => {
                        done = true;
                        break;
                    }
                    '\x7f' | '\x08' => {
                        n.pop();
                    }
                    c if !c.is_control() => n.push(c),
                    _ => {}
                }
            }
            if done {
                if !n.trim().is_empty() {
                    ui.save_note(n.trim());
                }
            } else {
                ui.note = Some(n);
            }
            continue;
        }
        // SGR mouse: ESC [ < b ; x ; y M
        let s = String::from_utf8_lossy(&inp).to_string();
        if let Some(rest) = s.strip_prefix("\x1b[<") {
            let end = rest.find(['M', 'm']).unwrap_or(rest.len());
            let press = rest[end..].starts_with('M');
            let nums: Vec<i32> = rest[..end]
                .split(';')
                .filter_map(|t| t.parse().ok())
                .collect();
            if press && nums.len() == 3 && nums[0] == 0 {
                let (mx, my) = (nums[1], nums[2]);
                let hit = ui
                    .buttons
                    .iter()
                    .find(|(y, x1, x2, _)| *y == my && mx >= *x1 && mx < *x2)
                    .map(|b| b.3.clone());
                if let Some(a) = hit {
                    ui.act(a, &mut out);
                }
            }
            if ui.quit {
                break;
            }
            continue;
        }
        if s.starts_with('\x1b') {
            if ui.settings_only && s == "\x1b" {
                break; // Esc closes the settings popup
            }
            continue;
        }
        let c = inp[0] as char;
        if ui.settings_only {
            match c {
                'q' | '\x03' => break,
                'p' => ui.act(Act::Preview, &mut out),
                'n' => ui.act(Act::Note, &mut out),
                _ => {}
            }
            continue;
        }
        let a = match c {
            'q' | '\x03' => break,
            'r' => Some(Act::Again),
            'x' => Some(Act::Random),
            'z' => Some(Act::Chain),
            'h' => Some(Act::AllToMe),
            's' => Some(Act::Clear),
            'n' => Some(Act::Note),
            c => KEYS
                .find(c)
                .and_then(|i| ui.panes.get(i))
                .map(|p| Act::Pane(p.0.clone())),
        };
        if let Some(a) = a {
            ui.act(a, &mut out);
        }
    }
    Ok(())
}

/// Build demo tabs in the current workspace: each has the playground on the left.
#[allow(clippy::needless_range_loop)] // grid rows and columns read clearer as indices
fn setup() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let ws = std::env::var("HERDR_WORKSPACE_ID").ok();
    let id = |v: &Value| -> String {
        v.get("pane")
            .or_else(|| v.get("root_pane"))
            .and_then(|p| p["pane_id"].as_str())
            .unwrap_or("")
            .to_string()
    };
    let split = |p: &str, dir: &str, ratio: f64| -> Result<String, String> {
        Ok(id(&herdr::call(&[
            "pane",
            "split",
            p,
            "--direction",
            dir,
            "--ratio",
            &format!("{ratio}"),
            "--no-focus",
        ])?))
    };
    let name = |p: &str, l: &str| {
        let _ = herdr::call(&["pane", "rename", p, l]);
    };
    let new_tab = |label: &str| -> Result<String, String> {
        let mut a = vec!["tab", "create", "--label", label, "--no-focus"];
        if let Some(w) = ws.as_deref() {
            a.extend(["--workspace", w]);
        }
        Ok(id(&herdr::call(&a)?))
    };
    let start = |p: &str| {
        let _ = herdr::run_raw(&[
            "pane",
            "run",
            p,
            &format!("clear; '{}' playground", exe.display()),
        ]);
    };

    // 1: control + 3x4 grid of agents
    let k = new_tab("spark 1 grid")?;
    name(&k, "control");
    let c1 = split(&k, "right", 0.34)?;
    let c2 = split(&c1, "right", 0.333)?;
    let c3 = split(&c2, "right", 0.5)?;
    let names = [
        "reklam", "iade", "karusel", "balon", "lobi", "paywall", "duyuru", "fiyat", "pencere",
        "sekme", "model", "erkek",
    ];
    let mut col_panes = vec![];
    for c in [&c1, &c2, &c3] {
        let a = split(c, "down", 0.25)?;
        let b = split(&a, "down", 0.333)?;
        let d = split(&b, "down", 0.5)?;
        col_panes.push(vec![c.clone(), a, b, d]);
    }
    let mut i = 0;
    for row in 0..4 {
        for col in 0..3 {
            name(&col_panes[col][row], names[i]);
            i += 1;
        }
    }
    start(&k);
    // 2: side by side
    let k = new_tab("spark 2 side-by-side")?;
    name(&k, "control");
    let a = split(&k, "right", 0.36)?;
    let b = split(&a, "right", 0.5)?;
    name(&a, "left");
    name(&b, "right");
    start(&k);
    // 3: 2x2
    let k = new_tab("spark 3 two-by-two")?;
    name(&k, "control");
    let a = split(&k, "right", 0.36)?;
    let b = split(&a, "right", 0.5)?;
    let c = split(&a, "down", 0.5)?;
    let d = split(&b, "down", 0.5)?;
    for (p, l) in [
        (&a, "top-left"),
        (&b, "top-right"),
        (&c, "bottom-left"),
        (&d, "bottom-right"),
    ] {
        name(p, l);
    }
    start(&k);
    // 4: mixed
    let k = new_tab("spark 4 mixed")?;
    name(&k, "control");
    let a = split(&k, "right", 0.36)?;
    let b = split(&a, "right", 0.62)?;
    let c = split(&a, "down", 0.4)?;
    let e = split(&c, "right", 0.5)?;
    let f = split(&b, "down", 0.3)?;
    let g = split(&f, "down", 0.5)?;
    let h = split(&g, "right", 0.5)?;
    for (n, p) in [&a, &b, &c, &e, &f, &g, &h].iter().enumerate() {
        name(p, &format!("agent{}", n + 1));
    }
    start(&k);
    // 5: narrow columns
    let k = new_tab("spark 5 columns")?;
    name(&k, "control");
    let mut cur = split(&k, "right", 0.36)?;
    name(&cur, "c1");
    for i in (2..=6).rev() {
        let nx = split(&cur, "right", 1.0 - 1.0 / i as f64)?;
        name(&nx, &format!("c{}", 8 - i));
        cur = nx;
    }
    start(&k);
    println!("demo tabs created: spark 1 grid ... spark 5 columns");
    Ok(())
}
