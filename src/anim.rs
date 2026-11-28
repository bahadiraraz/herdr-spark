//! The spark: a snake of lit border lines running through the gaps with an icon
//! in front, then an arrival burst (border wave, icon dive, sparks).

use crate::config::{is_wide, mix, Config, Rgb};
use crate::geometry::{edge_cells, heavy, is_box, path_edges, Chip, End, Pt, Scene};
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
    dst: &End,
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
                let sides = lit_sides(scene, &edges[i], cfg.lines);
                for (cell, side) in sides {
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
                    // a pane's name tag on the border keeps its letters and lights up
                    let g = if is_box(&base_g) || o.is_none() {
                        heavy(&base_g, side)
                    } else {
                        base_g
                    };
                    cells.insert(cell, Cell::fg(&g, col));
                }
            }
            if hi >= 1 && p < 1.0 {
                let hc = lit_sides(scene, &edges[hi - 1], 1);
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

    let tb = Instant::now();
    let dst = match dst {
        End::Pane(id) => id.as_str(),
        End::Chip(chip) => {
            frames += chip_glow(scene, chip, painter, cfg, slow);
            return Stats {
                path_edges: l,
                travel_ms,
                burst_ms: ms_since(tb),
                total_ms: ms_since(t0),
                frames,
            };
        }
    };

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

/// The border cells lit for one gap segment. One line: the upper side of a
/// horizontal gap and the left side of a vertical one (they meet in the same
/// corner cell, so turns stay continuous). At the edge of the pane area the
/// outer side is the tab bar (never drawn on) or the sidebar's separator line.
fn lit_sides(scene: &Scene, e: &crate::geometry::Edge, lines: u32) -> Vec<(Pt, char)> {
    let mut sides: Vec<(Pt, char)> = edge_cells(e)
        .into_iter()
        .filter(|(c, _)| c.1 >= 0 && c.1 < scene.area_h && c.0 < scene.area_w)
        .filter(|(c, _)| c.0 >= 0 || (c.0 == -1 && scene.sep.is_some()))
        .collect();
    if lines < 2 {
        sides.truncate(1);
    }
    sides
}

/// Arrival at a tab or a sidebar row: the name lights up like a struck match,
/// starting where the spark came in, then cools back to its own colours.
fn chip_glow(scene: &Scene, chip: &Chip, painter: &mut Painter, cfg: &Config, slow: f64) -> usize {
    let (white, ice, body) = cfg.palette();
    let dark: Rgb = (40, 42, 54);
    let cells = chip.cells();
    let n = cells.len().max(1) as f64;
    // where the spark touches the chip: under a tab, the sidebar side of a row
    let entry = if chip.top {
        (chip.node.0 - chip.x) as f64
    } else {
        n - 1.0
    };
    // the border cells right next to the chip glow with it
    let rim: Vec<(Pt, String, Rgb)> = if chip.top {
        (chip.x..chip.x + n as i32)
            .filter_map(|x| {
                scene
                    .original(x, 0)
                    .filter(|(g, _)| is_box(g))
                    .map(|(g, c)| ((x, 0), g, c))
            })
            .collect()
    } else {
        (chip.y - 1..=chip.y + 1)
            .filter_map(|y| scene.original(-1, y).map(|(g, c)| ((-1, y), g, c)))
            .collect()
    };
    let boom = 620.0 * slow * cfg.burst.max(0.35);
    let t0 = Instant::now();
    let mut frames = 0;
    loop {
        let q = (ms_since(t0) / boom).min(1.0);
        let front = q * 2.2 * n;
        let mut out: HashMap<Pt, Cell> = HashMap::new();
        for (i, (p, g)) in cells.iter().enumerate() {
            let d = (i as f64 - entry).abs();
            if q >= 0.92 || d > front {
                out.insert(*p, Cell::styled(g, chip.fg, chip.bg, false));
                continue;
            }
            // just reached: white hot; then cyan; then back to the chip's colours
            let heat = ((front - d) / n.max(4.0)).min(1.0);
            let (fg, bg) = if q < 0.55 {
                (dark, mix(white, body, heat * 0.9))
            } else {
                let k = (q - 0.55) / 0.37;
                let back = chip.bg.unwrap_or(dark);
                (mix(dark, chip.fg, k), mix(body, back, k))
            };
            out.insert(*p, Cell::styled(g, fg, Some(bg), true));
        }
        for (p, g, c) in &rim {
            let col = if q < 0.5 {
                mix(white, ice, q * 2.0)
            } else {
                mix(body, *c, (q - 0.5) / 0.5)
            };
            let side = if chip.top { 'T' } else { 'L' };
            let g = if q < 0.85 { heavy(g, side) } else { g.clone() };
            out.insert(*p, Cell::fg(&g, if q < 0.92 { col } else { *c }));
        }
        painter.frame(&out);
        frames += 1;
        if q >= 1.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    frames
}
