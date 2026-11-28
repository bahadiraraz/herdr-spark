//! The spark: a snake of lit border lines running through the gaps with an icon
//! in front, then an arrival burst (border wave, icon dive, sparks).

use crate::config::{is_wide, mix, Config, Rgb};
use crate::geometry::{edge_cells, heavy, path_edges, Pt, Scene};
use crate::paint::{Cell, Content, Painter};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub struct Stats {
    pub path_edges: usize,
    pub travel_ms: f64,
    pub burst_ms: f64,
    pub total_ms: f64,
    pub frames: usize,
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

#[allow(clippy::needless_range_loop)] // the snake index is also its distance from the head
pub fn animate(
    scene: &Scene,
    path: &[Pt],
    dst: &str,
    painter: &mut Painter,
    content: &Content,
    cfg: &Config,
    slow: f64,
) -> Stats {
    let (white, ice, body) = cfg.palette();
    let edges = path_edges(path);
    let l = edges.len();
    let t0 = Instant::now();
    let frame = Duration::from_millis(16);
    let travel = if l > 0 {
        (380.0 + 3.2 * l as f64).clamp(450.0, 800.0)
    } else {
        0.0
    } * slow;
    let snake = cfg.length;
    let head_len = cfg.head;
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let mut drawn: HashSet<Pt> = HashSet::new();
    let mut frames = 0usize;
    let ease = |p: f64| match cfg.easing.as_str() {
        "linear" => p,
        "ease-out" => 1.0 - (1.0 - p).powf(1.8),
        _ => p.powf(1.35),
    };
    let orig = |p: Pt| scene.original(p.0, p.1).map(|(g, c)| Cell::fg(&g, c));

    // ---- travel
    if l > 0 {
        loop {
            let p = (ms_since(t0) / travel).min(1.0);
            let head = ease(p) * l as f64;
            let hi = ((head as usize) + 1).min(l);
            let lo = hi.saturating_sub(snake);
            let mut cells: HashMap<Pt, Cell> = HashMap::new();
            for i in lo..hi {
                let d = (head - i as f64 - 0.5).max(0.0);
                // one line: the upper border of a horizontal gap, the left one of a vertical gap
                // (they meet in the same corner cell, so turns stay continuous)
                let sides = edge_cells(&edges[i]);
                let take = if cfg.lines >= 2 { sides.len() } else { 1 };
                for (cell, side) in sides.into_iter().take(take) {
                    let o = scene.original(cell.0, cell.1);
                    let base_g = o.as_ref().map(|x| x.0.clone()).unwrap_or_else(|| {
                        if side == 'L' || side == 'R' {
                            "│".into()
                        } else {
                            "─".into()
                        }
                    });
                    let crackle = 1.0 + (rng.next() - 0.5) * cfg.flicker;
                    let col: Rgb = if d < head_len {
                        mix(white, ice, d / head_len.max(0.1))
                    } else {
                        let k = ((d - head_len) / (snake as f64 - head_len).max(1.0) * crackle)
                            .min(1.0);
                        if k < 0.6 {
                            mix(ice, body, k * 1.6)
                        } else {
                            mix(body, mix(body, scene.border, 0.6), (k - 0.6) / 0.4)
                        }
                    };
                    cells.insert(cell, Cell::fg(&heavy(&base_g, side), col));
                }
            }
            if hi >= 1 && p < 1.0 {
                let hc = edge_cells(&edges[hi - 1]);
                let (a, b) = (path[hi - 1], path[hi]);
                if let (Some(&(c0, _)), Some(ic)) = (hc.first(), cfg.icon_for(b.0 - a.0, b.1 - a.1))
                {
                    // on a vertical gap a wide icon covers both border cells: centred on the gap
                    cells.insert(c0, Cell::fg(&ic, white));
                    if is_wide(&ic) {
                        cells.insert((c0.0 + 1, c0.1), Cell::skip());
                    }
                }
            }
            let mut out = cells.clone();
            for c in drawn.difference(&cells.keys().cloned().collect()) {
                if let Some(o) = orig(*c) {
                    out.insert(*c, o);
                }
            }
            painter.frame(&out);
            drawn = cells.keys().cloned().collect();
            frames += 1;
            if p >= 1.0 {
                break;
            }
            let next = t0 + frame * frames as u32;
            if let Some(d) = next.checked_duration_since(Instant::now()) {
                std::thread::sleep(d);
            }
        }
        let tail: HashMap<Pt, Cell> = drawn
            .iter()
            .filter_map(|c| orig(*c).map(|o| (*c, o)))
            .collect();
        painter.frame(&tail);
    }
    let travel_ms = ms_since(t0);

    // ---- arrival burst
    let r = scene.panes[dst];
    let ring = r.ring();
    let n = ring.len();
    let e = *path.last().unwrap_or(&(r.x, r.y));
    let i0 = (0..n)
        .min_by(|&a, &b| {
            let d = |p: Pt| {
                (p.0 as f64 + 0.5 - e.0 as f64).abs() + (p.1 as f64 + 0.5 - e.1 as f64).abs()
            };
            d(ring[a]).partial_cmp(&d(ring[b])).unwrap()
        })
        .unwrap_or(0);
    let ec = ring[i0];
    let base = if dst == scene.focused {
        scene.focus
    } else {
        scene.border
    };
    let mut rng2 = Rng(0xD1B54A32D192ED03);
    let sparks: Vec<(f64, f64)> = (0..22)
        .map(|k| {
            let a = 2.0 * std::f64::consts::PI * k as f64 / 22.0 + rng2.next() * 0.25;
            let sp = 0.7 + rng2.next() * 0.7;
            (a.cos() * 2.0 * sp, a.sin() * sp) // cells are ~1:2, stretch x
        })
        .collect();
    let spark_ch = ["\x1b[1m*", "\x1b[1m+", "•", "·"];
    let tb = Instant::now();
    if cfg.burst > 0.0 {
        let boom = 480.0 * slow * cfg.burst;
        let mut drawn_b: HashSet<Pt> = HashSet::new();
        // first cell inside the pane next to the entry point
        let step_in = |v: i32, lo: i32, hi: i32| {
            if v == lo {
                1
            } else if v == hi {
                -1
            } else {
                0
            }
        };
        let cc = (
            ec.0 + step_in(ec.0, r.x, r.x + r.w - 1),
            ec.1 + step_in(ec.1, r.y, r.y + r.h - 1),
        );
        loop {
            let q = (ms_since(tb) / boom).min(1.0);
            let mut cells: HashMap<Pt, Cell> = HashMap::new();
            let half = n as f64 / 2.0;
            let front = if cfg.wave {
                (q * 1.6 * half).min(half)
            } else {
                half
            };
            for (j, &cell) in ring.iter().enumerate() {
                let dj = ((j + n - i0) % n).min((i0 + n - j) % n) as f64;
                if dj > front {
                    continue;
                }
                let o = scene.original(cell.0, cell.1);
                let og = o
                    .as_ref()
                    .map(|x| x.0.clone())
                    .unwrap_or_else(|| "─".into());
                let mut g = heavy(&og, 'T');
                let mut col = if front - dj < 2.5 && q < 0.62 {
                    white
                } else {
                    mix(ice, body, (front - dj) / half.max(1.0) * 3.0)
                };
                if q > 0.62 {
                    col = mix(col, base, (q - 0.62) / 0.38);
                    if q > 0.85 {
                        g = og;
                    }
                }
                cells.insert(cell, Cell::fg(&g, col));
            }
            if q < 0.85 {
                let rr = q / 0.85;
                if let Some(ic) = cfg.icon_for(cc.0 - ec.0, cc.1 - ec.1) {
                    let fits =
                        content.is_free(cc) && (!is_wide(&ic) || content.is_free((cc.0 + 1, cc.1)));
                    if cfg.dive && rr < 0.25 && fits {
                        cells.insert(cc, Cell::fg(&ic, white));
                        if is_wide(&ic) {
                            cells.insert((cc.0 + 1, cc.1), Cell::skip());
                        }
                    }
                }
                if cfg.sparks {
                    for (sx, sy) in &sparks {
                        for (k, lag) in [0.0, 0.12, 0.24].iter().enumerate() {
                            let t = rr - lag;
                            if t <= 0.0 {
                                continue;
                            }
                            let dist = 1.5 + t * 11.0;
                            let p = (
                                (ec.0 as f64 + sx * dist).round() as i32,
                                (ec.1 as f64 + sy * dist * 0.9).round() as i32,
                            );
                            // sparks only land on empty cells: text on screen is never covered
                            if content.is_free(p) && !cells.contains_key(&p) {
                                let ch = spark_ch[((t * 3.2) as usize + k).min(3)];
                                cells.insert(
                                    p,
                                    Cell::fg(ch, mix(white, body, t * 1.3 + k as f64 * 0.3)),
                                );
                            }
                        }
                    }
                }
            }
            let mut out = cells.clone();
            for c in drawn_b.difference(&cells.keys().cloned().collect()) {
                if let Some(rest) = content.restore(*c) {
                    out.insert(*c, rest);
                } else if let Some(o) = orig(*c) {
                    out.insert(*c, o);
                }
            }
            painter.frame(&out);
            drawn_b.extend(cells.keys().cloned());
            frames += 1;
            if q >= 1.0 {
                break;
            }
            std::thread::sleep(frame);
        }
    }
    let burst_ms = ms_since(tb);
    Stats {
        path_edges: l,
        travel_ms,
        burst_ms,
        total_ms: ms_since(t0),
        frames,
    }
}
