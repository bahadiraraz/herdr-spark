//! Pane layout, the lattice of gaps between panes, and routing through it.
//!
//! Herdr draws every split pane with its own border, so two neighbours sit
//! side by side (`┐┌`). The visible "gap" is the space between the two border
//! lines; its centre is the boundary between the two border cells. Lattice
//! nodes live on cell corners and lattice edges run along pane borders.

use crate::config::Rgb;
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

pub type Pt = (i32, i32);

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn from_json(v: &Value) -> Rect {
        let g = |k: &str| v[k].as_i64().unwrap_or(0) as i32;
        Rect {
            x: g("x"),
            y: g("y"),
            w: g("width"),
            h: g("height"),
        }
    }
    pub fn center(&self) -> (f64, f64) {
        (
            self.x as f64 + self.w as f64 / 2.0,
            self.y as f64 + self.h as f64 / 2.0,
        )
    }
    pub fn perimeter(&self) -> HashSet<Pt> {
        let mut s = HashSet::new();
        for x in self.x..=self.x + self.w {
            s.insert((x, self.y));
            s.insert((x, self.y + self.h));
        }
        for y in self.y..=self.y + self.h {
            s.insert((self.x, y));
            s.insert((self.x + self.w, y));
        }
        s
    }
    /// Border cells clockwise from the top-left corner.
    pub fn ring(&self) -> Vec<Pt> {
        let (x, y, w, h) = (self.x, self.y, self.w, self.h);
        let mut v = vec![];
        for c in x..x + w {
            v.push((c, y));
        }
        for r in y + 1..y + h {
            v.push((x + w - 1, r));
        }
        for c in (x..x + w - 1).rev() {
            v.push((c, y + h - 1));
        }
        for r in (y + 1..y + h - 1).rev() {
            v.push((x, r));
        }
        v
    }
    pub fn inside(&self, c: i32, r: i32) -> bool {
        c > self.x && c < self.x + self.w - 1 && r > self.y && r < self.y + self.h - 1
    }
}

/// A spot in Herdr's own chrome that stands for a pane the user can't see: its
/// tab in the tab bar, or its workspace row in the sidebar.
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    /// first cell, pane-area coordinates (the chrome sits at negative x or y)
    pub x: i32,
    pub y: i32,
    pub text: String,
    pub fg: Rgb,
    pub bg: Option<Rgb>,
    /// lattice node where the spark meets it: under a tab, or beside a sidebar row
    pub node: Pt,
    /// true for a tab (the spark comes from below), false for a sidebar row
    pub top: bool,
}

impl Chip {
    pub fn cells(&self) -> Vec<(Pt, String)> {
        self.text
            .chars()
            .enumerate()
            .map(|(i, c)| ((self.x + i as i32, self.y), c.to_string()))
            .collect()
    }
}

/// One end of a spark.
#[derive(Clone, Debug)]
pub enum End {
    Pane(String),
    Chip(Chip),
}

pub fn is_box(g: &str) -> bool {
    matches!(g, "─" | "│" | "┌" | "┐" | "└" | "┘")
}

pub struct Scene {
    pub area_w: i32,
    pub area_h: i32,
    pub panes: HashMap<String, Rect>,
    pub focused: String,
    pub labels: HashMap<String, String>,
    owner: HashMap<Pt, String>,
    pub border: Rgb,
    pub focus: Rgb,
    /// colour of the line between the sidebar and the panes; None = no sidebar
    pub sep: Option<Rgb>,
}

pub fn border_glyph(r: &Rect, label: Option<&String>, c: i32, row: i32) -> String {
    let (top, bot, lef, rig) = (
        row == r.y,
        row == r.y + r.h - 1,
        c == r.x,
        c == r.x + r.w - 1,
    );
    let g = if top && lef {
        "┌"
    } else if top && rig {
        "┐"
    } else if bot && lef {
        "└"
    } else if bot && rig {
        "┘"
    } else if top {
        if let Some(l) = label {
            let s: Vec<char> = format!(" {l} ").chars().collect();
            let k = c - (r.x + 1);
            if k >= 0 && (k as usize) < s.len() && r.x + 1 + (s.len() as i32) < r.x + r.w - 1 {
                return s[k as usize].to_string();
            }
        }
        "─"
    } else if bot {
        "─"
    } else {
        "│"
    };
    g.to_string()
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    H,
    V,
}

#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub kind: Kind,
    pub x: i32,
    pub y: i32,
}

impl Scene {
    pub fn new(layout: &Value, labels: HashMap<String, String>, border: Rgb, focus: Rgb) -> Scene {
        let mut panes = HashMap::new();
        if let Some(arr) = layout["panes"].as_array() {
            for p in arr {
                panes.insert(
                    p["pane_id"].as_str().unwrap_or("").to_string(),
                    Rect::from_json(&p["rect"]),
                );
            }
        }
        let mut owner = HashMap::new();
        for (id, r) in &panes {
            for c in r.x..r.x + r.w {
                owner.insert((c, r.y), id.clone());
                owner.insert((c, r.y + r.h - 1), id.clone());
            }
            for row in r.y..r.y + r.h {
                owner.insert((r.x, row), id.clone());
                owner.insert((r.x + r.w - 1, row), id.clone());
            }
        }
        Scene {
            area_w: layout["area"]["width"].as_i64().unwrap_or(0) as i32,
            area_h: layout["area"]["height"].as_i64().unwrap_or(0) as i32,
            panes,
            focused: layout["focused_pane_id"].as_str().unwrap_or("").to_string(),
            labels,
            owner,
            border,
            focus,
            sep: None,
        }
    }

    /// What Herdr has drawn in a border cell: glyph and colour.
    pub fn original(&self, c: i32, r: i32) -> Option<(String, Rgb)> {
        if c == -1 && r >= 0 && r < self.area_h {
            return self.sep.map(|s| ("│".to_string(), s));
        }
        let id = self.owner.get(&(c, r))?;
        let g = border_glyph(&self.panes[id], self.labels.get(id), c, r);
        Some((
            g,
            if *id == self.focused {
                self.focus
            } else {
                self.border
            },
        ))
    }

    fn edges(&self) -> HashMap<(Kind, i32, i32), u32> {
        let mut cnt = HashMap::new();
        for r in self.panes.values() {
            for x in r.x..r.x + r.w {
                for y in [r.y, r.y + r.h] {
                    *cnt.entry((Kind::H, x, y)).or_insert(0) += 1;
                }
            }
            for y in r.y..r.y + r.h {
                for x in [r.x, r.x + r.w] {
                    *cnt.entry((Kind::V, x, y)).or_insert(0) += 1;
                }
            }
        }
        cnt
    }

    /// Dijkstra through the gaps. Turns cost extra; the outer edge is expensive.
    pub fn route(&self, sources: &HashMap<Pt, f64>, targets: &HashSet<Pt>) -> Vec<Pt> {
        let mut adj: HashMap<Pt, Vec<(Pt, f64, Kind)>> = HashMap::new();
        for ((kind, x, y), n) in self.edges() {
            let (a, b) = if kind == Kind::H {
                ((x, y), (x + 1, y))
            } else {
                ((x, y), (x, y + 1))
            };
            let cost = if n >= 2 { 1.0 } else { 6.0 };
            adj.entry(a).or_default().push((b, cost, kind));
            adj.entry(b).or_default().push((a, cost, kind));
        }
        #[derive(PartialEq)]
        struct St(f64, Pt, Option<Kind>);
        impl Eq for St {}
        impl Ord for St {
            fn cmp(&self, o: &Self) -> Ordering {
                o.0.partial_cmp(&self.0).unwrap_or(Ordering::Equal)
            }
        }
        impl PartialOrd for St {
            fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
                Some(self.cmp(o))
            }
        }
        const TURN: f64 = 3.0;
        let mut best: HashMap<(Pt, Option<Kind>), f64> = HashMap::new();
        let mut prev: HashMap<(Pt, Option<Kind>), (Pt, Option<Kind>)> = HashMap::new();
        let mut pq = BinaryHeap::new();
        let mut srcs: Vec<_> = sources.iter().collect();
        srcs.sort_by(|a, b| a.0.cmp(b.0));
        for (p, c0) in srcs {
            best.insert((*p, None), *c0);
            pq.push(St(*c0, *p, None));
        }
        let mut end = None;
        while let Some(St(d, p, k)) = pq.pop() {
            if d > *best.get(&(p, k)).unwrap_or(&f64::INFINITY) {
                continue;
            }
            if targets.contains(&p) {
                end = Some((p, k));
                break;
            }
            if let Some(ns) = adj.get(&p) {
                for (q, c, kind) in ns {
                    let nd = d
                        + c
                        + if k.is_some() && k != Some(*kind) {
                            TURN
                        } else {
                            0.0
                        };
                    let key = (*q, Some(*kind));
                    if nd < *best.get(&key).unwrap_or(&f64::INFINITY) {
                        best.insert(key, nd);
                        prev.insert(key, (p, k));
                        pq.push(St(nd, *q, Some(*kind)));
                    }
                }
            }
        }
        let mut st = match end {
            Some(e) => e,
            None => return vec![],
        };
        let mut path = vec![st.0];
        while let Some(p) = prev.get(&st) {
            st = *p;
            path.push(st.0);
        }
        path.reverse();
        path
    }

    fn shared_seam(&self, a: &str, b: &str) -> Option<Vec<Pt>> {
        let common: Vec<Pt> = self.panes[a]
            .perimeter()
            .intersection(&self.panes[b].perimeter())
            .cloned()
            .collect();
        if common.len() < 2 {
            return None;
        }
        let xs: HashSet<i32> = common.iter().map(|p| p.0).collect();
        let ys: HashSet<i32> = common.iter().map(|p| p.1).collect();
        if xs.len() == 1 {
            let x = *xs.iter().next().unwrap();
            let (lo, hi) = (*ys.iter().min().unwrap(), *ys.iter().max().unwrap());
            return Some((lo..=hi).map(|y| (x, y)).collect());
        }
        if ys.len() == 1 {
            let y = *ys.iter().next().unwrap();
            let (lo, hi) = (*xs.iter().min().unwrap(), *xs.iter().max().unwrap());
            return Some((lo..=hi).map(|x| (x, y)).collect());
        }
        None
    }

    /// Where the spark leaves/enters a pane.
    /// label: middle of the name tag on the top border; middle: middle of the side
    /// facing the other pane; corner: corner nearest the other pane; nearest: anywhere.
    fn anchors(&self, id: &str, other: (f64, f64), mode: &str) -> HashSet<Pt> {
        let r = self.panes[id];
        let (ox, oy) = other;
        match mode {
            "label" => {
                let n = self
                    .labels
                    .get(id)
                    .map(|l| l.chars().count() as i32)
                    .unwrap_or(0);
                [((r.x + 2 + n / 2).min(r.x + r.w - 1), r.y)]
                    .into_iter()
                    .collect()
            }
            "corner" => {
                let cs = [
                    (r.x, r.y),
                    (r.x + r.w, r.y),
                    (r.x, r.y + r.h),
                    (r.x + r.w, r.y + r.h),
                ];
                let best = cs
                    .iter()
                    .min_by(|a, b| {
                        let da = (a.0 as f64 - ox).abs() + 2.0 * (a.1 as f64 - oy).abs();
                        let db = (b.0 as f64 - ox).abs() + 2.0 * (b.1 as f64 - oy).abs();
                        da.partial_cmp(&db).unwrap()
                    })
                    .unwrap();
                [*best].into_iter().collect()
            }
            "middle" => {
                let (cx, cy) = r.center();
                let (dx, dy) = (ox - cx, oy - cy);
                let p = if dx.abs() / 2.0 > dy.abs() {
                    (if dx > 0.0 { r.x + r.w } else { r.x }, r.y + r.h / 2)
                } else {
                    (r.x + r.w / 2, if dy > 0.0 { r.y + r.h } else { r.y })
                };
                [p].into_iter().collect()
            }
            _ => r.perimeter(),
        }
    }

    fn corner_path(s: Rect, r: Rect) -> Vec<Pt> {
        let sp = s.perimeter();
        let rp = r.perimeter();
        let c = match sp.intersection(&rp).next() {
            Some(c) => *c,
            None => return vec![],
        };
        let (sx, sy) = s.center();
        let (rx, ry) = r.center();
        let arm = 7;
        let dx = if sx < c.0 as f64 { -1 } else { 1 };
        let dy = if ry > c.1 as f64 { 1 } else { -1 };
        let mut a: Vec<Pt> = (1..=arm)
            .rev()
            .map(|i| (c.0 + dx * i, c.1))
            .filter(|p| sp.contains(p))
            .collect();
        let mut b: Vec<Pt> = (1..=arm)
            .map(|i| (c.0, c.1 + dy * i))
            .filter(|p| rp.contains(p))
            .collect();
        if a.len() < 2 || b.len() < 2 {
            let dy2 = if sy < c.1 as f64 { -1 } else { 1 };
            let dx2 = if rx > c.0 as f64 { 1 } else { -1 };
            a = (1..=arm)
                .rev()
                .map(|i| (c.0, c.1 + dy2 * i))
                .filter(|p| sp.contains(p))
                .collect();
            b = (1..=arm)
                .map(|i| (c.0 + dx2 * i, c.1))
                .filter(|p| rp.contains(p))
                .collect();
        }
        a.push(c);
        a.extend(b);
        a
    }

    /// Route from `src` to `dst`. `offscreen` = Some("tab"|"workspace") when the
    /// sender is not visible: the spark then comes in from the tab bar or the sidebar.
    pub fn plan(
        &self,
        src: &str,
        dst: &str,
        offscreen: Option<&str>,
        exit: &str,
        enter: &str,
    ) -> Vec<Pt> {
        let r = self.panes[dst];
        if let Some(off) = offscreen {
            let targets = if enter == "label" {
                self.anchors(dst, (0.0, 0.0), "label")
            } else {
                r.perimeter()
            };
            let (cx, cy) = r.center();
            let sources: HashMap<Pt, f64> = if off == "tab" {
                (0..=self.area_w)
                    .map(|x| ((x, 0), (x as f64 - cx).abs() * 0.2))
                    .collect()
            } else {
                (0..=self.area_h)
                    .map(|y| ((0, y), (y as f64 - cy).abs() * 0.2))
                    .collect()
            };
            return self.route(&sources, &targets);
        }
        let s = self.panes[src];
        if exit == "nearest" && enter == "nearest" {
            if let Some(seam) = self.shared_seam(src, dst) {
                return seam;
            }
        }
        let sources = self.anchors(src, r.center(), exit);
        let targets = self.anchors(dst, s.center(), enter);
        let srcmap: HashMap<Pt, f64> = sources.iter().map(|p| (*p, 0.0)).collect();
        let mut path = self.route(&srcmap, &targets);
        if path.len() < 2 {
            if exit == "nearest" && enter == "nearest" {
                path = Scene::corner_path(s, r);
            } else {
                let t2: HashSet<Pt> = r.perimeter().difference(&sources).cloned().collect();
                let p2 = self.route(&srcmap, &t2);
                if !p2.is_empty() {
                    path = p2;
                }
            }
        }
        path
    }
}

impl Scene {
    fn end_point(&self, e: &End) -> (f64, f64) {
        match e {
            End::Pane(id) => self.panes[id].center(),
            End::Chip(c) => (c.node.0 as f64, c.node.1 as f64),
        }
    }

    /// Route between any two ends: panes on screen, tabs, sidebar rows.
    pub fn plan_ends(&self, src: &End, dst: &End, exit: &str, enter: &str) -> Vec<Pt> {
        if let (End::Pane(s), End::Pane(d)) = (src, dst) {
            return self.plan(s, d, None, exit, enter);
        }
        let nodes = |e: &End, other: (f64, f64), mode: &str| -> HashSet<Pt> {
            match e {
                End::Pane(id) => self.anchors(id, other, mode),
                End::Chip(c) => [c.node].into_iter().collect(),
            }
        };
        let s = nodes(src, self.end_point(dst), exit);
        let t = nodes(dst, self.end_point(src), enter);
        if s == t {
            return vec![];
        }
        let srcmap: HashMap<Pt, f64> = s.iter().map(|p| (*p, 0.0)).collect();
        let path = self.route(&srcmap, &t);
        if path.len() < 2 {
            if let End::Pane(id) = dst {
                // the label anchor can be cut off from the lattice: any border point will do
                let t2 = self.panes[id].perimeter();
                return self.route(&srcmap, &t2);
            }
        }
        path
    }
}

pub fn path_edges(path: &[Pt]) -> Vec<Edge> {
    path.windows(2)
        .map(|w| {
            let ((x1, y1), (x2, y2)) = (w[0], w[1]);
            if y1 == y2 {
                Edge {
                    kind: Kind::H,
                    x: x1.min(x2),
                    y: y1,
                }
            } else {
                Edge {
                    kind: Kind::V,
                    x: x1,
                    y: y1.min(y2),
                }
            }
        })
        .collect()
}

/// The two border cells either side of a gap segment ('L','R','T','B' = which
/// side of the cell the gap is on). Cells above the pane area are skipped.
pub fn edge_cells(e: &Edge) -> Vec<(Pt, char)> {
    let v = match e.kind {
        Kind::V => vec![((e.x - 1, e.y), 'R'), ((e.x, e.y), 'L')],
        Kind::H => vec![((e.x, e.y - 1), 'B'), ((e.x, e.y), 'T')],
    };
    // x = -1 is the sidebar's separator line; callers decide what to draw on
    v.into_iter()
        .filter(|(c, _)| c.0 >= -1 && c.1 >= 0)
        .collect()
}

pub fn heavy(g: &str, side: char) -> String {
    match g {
        "─" => "━",
        "│" => "┃",
        "┌" => "┏",
        "┐" => "┓",
        "└" => "┗",
        "┘" => "┛",
        _ => {
            if side == 'L' || side == 'R' {
                "┃"
            } else {
                "━"
            }
        }
    }
    .to_string()
}
