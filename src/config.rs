//! Settings live in Herdr's per-plugin config directory as TOML:
//! `$SPARK_CONFIG`, else `$HERDR_PLUGIN_CONFIG_DIR/config.toml` (set by Herdr for
//! plugin processes), else `~/.config/herdr/plugins/config/herdr-spark/config.toml`.
//! Every key is optional and falls back to the defaults below. Saving keeps the
//! user's comments and layout (toml_edit).

use serde_json::{json, Map, Value};
use std::path::PathBuf;
use toml_edit::{value, DocumentMut, Item};

pub type Rgb = (u8, u8, u8);

pub const PLUGIN_ID: &str = "herdr-spark";

/// (key, default, one-line help) in display order.
pub fn schema() -> Vec<(&'static str, Value, &'static str)> {
    vec![
        (
            "duration",
            json!(1.0),
            "duration multiplier: 0.5 = twice as fast, 2 = twice as slow",
        ),
        ("length", json!(10), "snake length in cells"),
        ("head", json!(2.0), "length of the white-hot head in cells"),
        (
            "lines",
            json!(1),
            "1 = light one border line of the gap, 2 = both",
        ),
        (
            "burst",
            json!(1.0),
            "arrival burst duration multiplier, 0 = no burst",
        ),
        (
            "color",
            json!("cyan"),
            "cyan | purple | gold | green | red | white",
        ),
        ("easing", json!("ease-in"), "ease-in | linear | ease-out"),
        (
            "flicker",
            json!(0.35),
            "brightness crackle along the snake, 0 = none",
        ),
        (
            "icon",
            json!("none"),
            "head icon: none | ⚡ | ● | ◆ | ★ | arrow",
        ),
        (
            "exit",
            json!("label"),
            "where the spark leaves the sender: label | middle | corner | nearest",
        ),
        (
            "enter",
            json!("label"),
            "where the spark enters the receiver: label | middle | corner | nearest",
        ),
        (
            "wave",
            json!(true),
            "arrival: a light wave runs around the receiver's border",
        ),
        (
            "sparks",
            json!(true),
            "arrival: sparks land on empty cells of the receiver (never on text)",
        ),
        (
            "dive",
            json!(true),
            "arrival: the head icon dives into the receiver pane",
        ),
        (
            "border_color",
            json!("#6272a4"),
            "your theme's unfocused pane border (Dracula default)",
        ),
        (
            "focus_color",
            json!("#bd93f9"),
            "your theme's focused pane border",
        ),
        (
            "separator_color",
            json!("#282a36"),
            "your theme's line between the sidebar and the panes",
        ),
        (
            "background_check",
            json!(""),
            "agents outside Herdr: a command run as `<command> <name>`; exit 0 = it is one",
        ),
        (
            "background_workspace",
            json!(""),
            "the workspace whose sidebar row stands for those agents (name or prefix)",
        ),
    ]
}

pub fn defaults() -> Value {
    Value::Object(
        schema()
            .into_iter()
            .map(|(k, v, _)| (k.to_string(), v))
            .collect(),
    )
}

pub fn config_path() -> PathBuf {
    if let Ok(p) = std::env::var("SPARK_CONFIG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(d) = std::env::var("HERDR_PLUGIN_CONFIG_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d).join("config.toml");
        }
    }
    let base = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| s.starts_with('/'))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".config")
        });
    base.join("herdr/plugins/config")
        .join(PLUGIN_ID)
        .join("config.toml")
}

fn item_to_json(it: &Item) -> Option<Value> {
    let v = it.as_value()?;
    if let Some(b) = v.as_bool() {
        return Some(json!(b));
    }
    if let Some(i) = v.as_integer() {
        return Some(json!(i));
    }
    if let Some(f) = v.as_float() {
        return Some(json!(f));
    }
    v.as_str().map(|s| json!(s))
}

fn read_doc() -> DocumentMut {
    std::fs::read_to_string(config_path())
        .ok()
        .and_then(|s| s.parse::<DocumentMut>().ok())
        .unwrap_or_default()
}

pub fn load_value() -> Map<String, Value> {
    let mut cfg = defaults().as_object().unwrap().clone();
    let doc = read_doc();
    for (k, it) in doc.iter() {
        if let Some(v) = item_to_json(it) {
            cfg.insert(k.to_string(), v);
        }
    }
    cfg
}

/// The commented template written the first time settings are saved.
pub fn template() -> String {
    let mut s = String::from(
        "# herdr-spark settings. Every key is optional; delete a line to go back to the default.\n\
         # Open the settings screen with: herdr plugin action invoke herdr-spark.settings\n\n",
    );
    for (k, v, help) in schema() {
        s.push_str(&format!("# {help}\n{k} = {}\n\n", toml_literal(&v)));
    }
    s
}

fn toml_literal(v: &Value) -> String {
    match v {
        Value::String(s) => format!("{:?}", s),
        Value::Number(n) if n.is_f64() => {
            let f = n.as_f64().unwrap();
            if f.fract() == 0.0 {
                format!("{f:.1}")
            } else {
                format!("{f}")
            }
        }
        other => other.to_string(),
    }
}

pub fn save_value(cfg: &Map<String, Value>) -> std::io::Result<()> {
    let p = config_path();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut doc = if p.exists() {
        read_doc()
    } else {
        template().parse::<DocumentMut>().unwrap_or_default()
    };
    for (k, v) in cfg {
        let nv = match v {
            Value::Bool(b) => value(*b),
            Value::Number(n) if n.is_i64() => value(n.as_i64().unwrap()),
            Value::Number(n) => value(n.as_f64().unwrap_or(0.0)),
            Value::String(s) => value(s.as_str()),
            _ => continue,
        };
        // keep the existing decoration (comments) when the key is already there
        match doc.get_mut(k).and_then(|it| it.as_value_mut()) {
            Some(old) => {
                let decor = old.decor().clone();
                *old = nv.into_value().unwrap();
                *old.decor_mut() = decor;
            }
            None => {
                doc[k.as_str()] = nv;
            }
        }
    }
    std::fs::write(p, doc.to_string())
}

pub struct Config {
    pub duration: f64,
    pub length: usize,
    pub head: f64,
    pub lines: u32,
    pub burst: f64,
    pub color: String,
    pub easing: String,
    pub flicker: f64,
    pub icon: String,
    pub exit: String,
    pub enter: String,
    pub wave: bool,
    pub sparks: bool,
    pub dive: bool,
    pub border: Rgb,
    pub focus: Rgb,
    pub sep: Rgb,
    pub background_check: String,
    pub background_workspace: String,
}

fn f(m: &Map<String, Value>, k: &str, d: f64) -> f64 {
    m.get(k).and_then(|v| v.as_f64()).unwrap_or(d)
}
fn s(m: &Map<String, Value>, k: &str, d: &str) -> String {
    m.get(k).and_then(|v| v.as_str()).unwrap_or(d).to_string()
}
fn b(m: &Map<String, Value>, k: &str, d: bool) -> bool {
    m.get(k).and_then(|v| v.as_bool()).unwrap_or(d)
}

pub fn hex(s: &str, fallback: Rgb) -> Rgb {
    let t = s.trim_start_matches('#');
    if t.len() != 6 {
        return fallback;
    }
    let p = |i: usize| u8::from_str_radix(&t[i..i + 2], 16).ok();
    match (p(0), p(2), p(4)) {
        (Some(r), Some(g), Some(b)) => (r, g, b),
        _ => fallback,
    }
}

impl Config {
    pub fn load() -> Config {
        let m = load_value();
        Config {
            duration: f(&m, "duration", 1.0),
            length: f(&m, "length", 10.0).max(3.0) as usize,
            head: f(&m, "head", 2.0),
            lines: if f(&m, "lines", 1.0) >= 2.0 { 2 } else { 1 },
            burst: f(&m, "burst", 1.0),
            color: s(&m, "color", "cyan"),
            easing: s(&m, "easing", "ease-in"),
            flicker: f(&m, "flicker", 0.35),
            icon: s(&m, "icon", "none"),
            exit: s(&m, "exit", "label"),
            enter: s(&m, "enter", "label"),
            wave: b(&m, "wave", true),
            sparks: b(&m, "sparks", true),
            dive: b(&m, "dive", true),
            border: hex(&s(&m, "border_color", "#6272a4"), (98, 114, 164)),
            focus: hex(&s(&m, "focus_color", "#bd93f9"), (189, 147, 249)),
            sep: hex(&s(&m, "separator_color", "#282a36"), (40, 42, 54)),
            background_check: s(&m, "background_check", ""),
            background_workspace: s(&m, "background_workspace", ""),
        }
    }

    /// (white-hot, ice, body) colours of the chosen palette.
    pub fn palette(&self) -> (Rgb, Rgb, Rgb) {
        match self.color.as_str() {
            "purple" => ((255, 255, 255), (235, 215, 255), (189, 147, 249)),
            "gold" => ((255, 255, 240), (255, 240, 180), (255, 190, 60)),
            "green" => ((255, 255, 255), (210, 255, 220), (80, 250, 123)),
            "red" => ((255, 255, 255), (255, 210, 210), (255, 85, 85)),
            "white" => ((255, 255, 255), (240, 240, 240), (200, 205, 215)),
            _ => ((255, 255, 255), (200, 250, 255), (70, 225, 255)),
        }
    }

    /// Head icon for a move of (dx, dy); None when icons are off.
    pub fn icon_for(&self, dx: i32, dy: i32) -> Option<String> {
        match self.icon.as_str() {
            "none" | "" => None,
            "arrow" | "▶" => Some(
                if dx > 0 {
                    "▶"
                } else if dx < 0 {
                    "◀"
                } else if dy > 0 {
                    "▼"
                } else {
                    "▲"
                }
                .to_string(),
            ),
            other => Some(other.to_string()),
        }
    }
}

pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// Terminal cell width of a glyph (only the cases this tool draws).
pub fn is_wide(g: &str) -> bool {
    let c = match g.chars().next() {
        Some(c) => c as u32,
        None => return false,
    };
    matches!(c,
        0x1100..=0x115F | 0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE
        | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB
        | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3
        | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E
        | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C
        | 0x2B50 | 0x2B55 | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x1FA70..=0x1FAFF)
}
