//! Writing cells straight to the terminals of local Herdr clients, and reading
//! a pane's visible content so the burst never covers what is on screen.

use crate::config::{is_wide, Rgb};
use crate::geometry::{Pt, Rect};
use std::collections::HashMap;
use std::os::fd::RawFd;

/// A cell to draw. `fg: None` means `glyph` carries its own SGR and is written verbatim.
/// An empty glyph marks the right half of a wide glyph: left untouched.
#[derive(Clone, PartialEq, Debug)]
pub struct Cell {
    pub glyph: String,
    pub fg: Option<Rgb>,
    /// background (None = the terminal's own) and bold, used by the chrome glow
    pub bg: Option<Rgb>,
    pub bold: bool,
}

impl Cell {
    pub fn fg(g: &str, c: Rgb) -> Cell {
        Cell {
            glyph: g.to_string(),
            fg: Some(c),
            bg: None,
            bold: false,
        }
    }
    pub fn styled(g: &str, fg: Rgb, bg: Option<Rgb>, bold: bool) -> Cell {
        Cell {
            glyph: g.to_string(),
            fg: Some(fg),
            bg,
            bold,
        }
    }
    pub fn raw(s: String) -> Cell {
        Cell {
            glyph: s,
            fg: None,
            bg: None,
            bold: false,
        }
    }
    pub fn skip() -> Cell {
        Cell::raw(String::new())
    }
}

struct Out {
    pid: i32,
    fd: RawFd,
    xo: i32,
    yo: i32,
    rows: i32,
}

/// Where the pane area sits on a client's screen: the sidebar is left of it
/// (`xo` columns, separator included) and the tab bar above it (`yo` rows).
#[derive(Clone, Copy, Debug)]
pub struct Screen {
    pub xo: i32,
    pub yo: i32,
    pub rows: i32,
}

pub struct Painter {
    outs: Vec<Out>,
    shown: HashMap<Pt, Cell>,
    pub bytes: usize,
    pub failed: bool,
    frames: u64,
}

fn tty_size(fd: RawFd) -> Option<(i32, i32)> {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) } != 0 {
        return None;
    }
    Some((ws.ws_col as i32, ws.ws_row as i32))
}

impl Painter {
    pub fn new(clients: &[(i32, String)], area_w: i32, area_h: i32) -> Painter {
        let mut outs = vec![];
        for (pid, tty) in clients {
            let path = match std::ffi::CString::new(tty.as_str()) {
                Ok(p) => p,
                Err(_) => continue,
            };
            let fd = unsafe {
                libc::open(
                    path.as_ptr(),
                    libc::O_WRONLY | libc::O_NOCTTY | libc::O_NONBLOCK,
                )
            };
            if fd < 0 {
                continue;
            }
            match tty_size(fd) {
                // sidebar on the left, tab bar on top: the pane area is the bottom-right block
                Some((cols, rows)) if cols >= area_w && rows >= area_h && rows - area_h <= 2 => {
                    outs.push(Out {
                        pid: *pid,
                        fd,
                        xo: cols - area_w,
                        yo: rows - area_h,
                        rows,
                    });
                }
                _ => unsafe {
                    libc::close(fd);
                }, // size mismatch: skip this client
            }
        }
        Painter {
            outs,
            shown: HashMap::new(),
            bytes: 0,
            failed: false,
            frames: 0,
        }
    }

    pub fn clients(&self) -> usize {
        self.outs.len()
    }

    /// Screen geometry of the first client (the chrome is laid out from it).
    pub fn screen(&self) -> Option<Screen> {
        self.outs.first().map(|o| Screen {
            xo: o.xo,
            yo: o.yo,
            rows: o.rows,
        })
    }

    /// Finish partial writes; a half-written escape sequence would corrupt the
    /// cursor and synchronized-output state, so either everything goes or we give up.
    fn write_all(fd: RawFd, data: &[u8]) -> bool {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(250);
        let mut off = 0;
        while off < data.len() {
            let n = unsafe { libc::write(fd, data[off..].as_ptr() as *const _, data.len() - off) };
            if n > 0 {
                off += n as usize;
                continue;
            }
            let err = std::io::Error::last_os_error();
            if err.kind() != std::io::ErrorKind::WouldBlock
                && err.kind() != std::io::ErrorKind::Interrupted
            {
                return false;
            }
            if std::time::Instant::now() > end {
                return false;
            }
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLOUT,
                revents: 0,
            };
            unsafe { libc::poll(&mut pfd, 1, 10) };
        }
        true
    }

    /// Draw cells (pane-area coordinates); only cells that changed are written.
    pub fn frame(&mut self, cells: &HashMap<Pt, Cell>) {
        // Every 4th frame rewrite everything: another spark finishing at the same time
        // makes Herdr repaint the screen, which would otherwise wipe our cells.
        self.frames += 1;
        let resync = self.frames.is_multiple_of(4);
        let mut diff: Vec<(Pt, Cell)> = cells
            .iter()
            .filter(|(k, v)| resync || self.shown.get(*k) != Some(*v))
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        if diff.is_empty() {
            return;
        }
        diff.sort_by_key(|(p, _)| (p.1, p.0));
        for (k, v) in &diff {
            self.shown.insert(*k, v.clone());
        }
        for o in &self.outs {
            let mut buf = String::from("\x1b[?2026h\x1b7"); // synchronized update, save cursor + attrs
            let mut last_fg: Option<(Rgb, Option<Rgb>, bool)> = None;
            let mut last_pos: Option<Pt> = None;
            for ((c, r), cell) in &diff {
                let (ac, ar) = (c + o.xo, r + o.yo);
                if ac < 0 || ar < 0 {
                    continue;
                }
                if cell.glyph.is_empty() {
                    last_pos = None;
                    continue;
                }
                if last_pos != Some((ac, ar)) {
                    buf.push_str(&format!("\x1b[{};{}H", ar + 1, ac + 1));
                }
                match cell.fg {
                    Some(fg) => {
                        let style = (fg, cell.bg, cell.bold);
                        if last_fg != Some(style) {
                            buf.push_str(&format!("\x1b[0;38;2;{};{};{}", fg.0, fg.1, fg.2));
                            if let Some(bg) = cell.bg {
                                buf.push_str(&format!(";48;2;{};{};{}", bg.0, bg.1, bg.2));
                            }
                            buf.push_str(if cell.bold { ";1m" } else { "m" });
                            last_fg = Some(style);
                        }
                    }
                    None => {
                        buf.push_str("\x1b[0m");
                        last_fg = None;
                    }
                }
                buf.push_str(&cell.glyph);
                if cell.fg.is_none() || cell.glyph.starts_with('\x1b') {
                    last_fg = None;
                }
                let vis = cell.glyph.rsplit('m').next().unwrap_or("");
                last_pos = Some((ac + if is_wide(vis) { 2 } else { 1 }, ar));
            }
            buf.push_str("\x1b[0m\x1b8\x1b[?2026l");
            self.bytes += buf.len();
            if !Painter::write_all(o.fd, buf.as_bytes()) {
                self.failed = true;
            }
        }
    }

    /// Ask every client to repaint from Herdr's own model (same as a window resize).
    pub fn finish(self) {
        for o in &self.outs {
            unsafe {
                libc::kill(o.pid, libc::SIGWINCH);
                libc::close(o.fd);
            }
        }
    }
}

/// What is visible inside a pane, cell by cell.
pub struct Content {
    /// (col,row) in pane-area coordinates -> verbatim restore string (SGR + char),
    /// present only for cells that are empty and safe to draw over.
    free: HashMap<Pt, String>,
    rect: Rect,
    loaded: bool,
}

fn sgr_has_background(sgr: &str) -> bool {
    for seq in sgr.split('\x1b').filter(|s| !s.is_empty()) {
        let params = seq.trim_start_matches('[').trim_end_matches('m');
        let toks: Vec<&str> = params.split(';').collect();
        let mut i = 0;
        while i < toks.len() {
            match toks[i] {
                "38" | "58" => i += if toks.get(i + 1) == Some(&"5") { 3 } else { 5 },
                "48" => return true,
                "7" | "40" | "41" | "42" | "43" | "44" | "45" | "46" | "47" | "100" | "101"
                | "102" | "103" | "104" | "105" | "106" | "107" => return true,
                _ => i += 1,
            }
        }
    }
    false
}

impl Content {
    /// Parse `herdr pane read --format ansi` output for a pane drawn at `rect`.
    pub fn parse(text: &str, rect: Rect) -> Content {
        let mut taken: HashMap<Pt, ()> = HashMap::new();
        let mut free: HashMap<Pt, String> = HashMap::new();
        let (ox, oy) = (rect.x + 1, rect.y + 1);
        let (mut row, mut col) = (0i32, 0i32);
        let mut sgr = String::new();
        let mut it = text.chars().peekable();
        while let Some(ch) = it.next() {
            match ch {
                '\x1b' => match it.peek() {
                    Some('[') => {
                        it.next();
                        let mut p = String::new();
                        let mut fin = ' ';
                        for c in it.by_ref() {
                            if ('@'..='~').contains(&c) {
                                fin = c;
                                break;
                            }
                            p.push(c);
                        }
                        if fin == 'm' {
                            if p.is_empty() || p == "0" {
                                sgr.clear();
                            } else if p.starts_with("0;") {
                                sgr = format!("\x1b[{p}m");
                            } else {
                                sgr.push_str(&format!("\x1b[{p}m"));
                            }
                        }
                    }
                    Some(']') => {
                        // OSC: skip to BEL or ST
                        it.next();
                        while let Some(c) = it.next() {
                            if c == '\x07' {
                                break;
                            }
                            if c == '\x1b' {
                                it.next();
                                break;
                            }
                        }
                    }
                    _ => {
                        it.next();
                    }
                },
                '\r' => {}
                '\n' => {
                    row += 1;
                    col = 0;
                }
                c if (c as u32) < 0x20 => {}
                c => {
                    let s = c.to_string();
                    let w = if is_wide(&s) { 2 } else { 1 };
                    let p = (ox + col, oy + row);
                    if c == ' ' && !sgr_has_background(&sgr) {
                        free.insert(p, format!("{sgr} "));
                    } else {
                        taken.insert(p, ());
                        if w == 2 {
                            taken.insert((p.0 + 1, p.1), ());
                        }
                    }
                    col += w;
                }
            }
        }
        // anything beyond the printed text is empty (Herdr trims trailing blanks)
        for r in rect.y + 1..rect.y + rect.h - 1 {
            for c in rect.x + 1..rect.x + rect.w - 2 {
                // last inner column may hold the scrollbar
                if !taken.contains_key(&(c, r)) {
                    free.entry((c, r)).or_insert_with(|| " ".to_string());
                }
            }
        }
        free.retain(|p, _| !taken.contains_key(p));
        Content {
            free,
            rect,
            loaded: true,
        }
    }

    pub fn unknown(rect: Rect) -> Content {
        Content {
            free: HashMap::new(),
            rect,
            loaded: false,
        }
    }

    /// True if the cell is empty, so drawing over it hides nothing.
    pub fn is_free(&self, p: Pt) -> bool {
        self.loaded && self.rect.inside(p.0, p.1) && self.free.contains_key(&p)
    }

    /// Exactly what was in the cell before we drew over it.
    pub fn restore(&self, p: Pt) -> Option<Cell> {
        self.free.get(&p).map(|s| Cell::raw(s.clone()))
    }
}
