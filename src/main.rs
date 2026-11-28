//! herdr-spark: an electric spark that jumps through the gaps between Herdr panes
//! whenever one agent messages another.

mod anim;
mod config;
mod geometry;
mod herdr;
mod paint;
mod playground;
mod shim;

use config::Config;
use geometry::{Chip, End, Rect, Scene};
use paint::{Content, Painter, Screen};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Instant;

const USAGE: &str =
    "herdr-spark: a spark that jumps between Herdr panes when agents message each other

Usage:
  herdr-spark send <from> <to> <message>   draw the spark, then deliver the message
  herdr-spark zap  <from> <to>             draw the spark only
  herdr-spark path <from> <to>             print the computed route as JSON
  herdr-spark settings                     settings screen (inside a Herdr pane or popup)
  herdr-spark open-settings                open the settings screen as a Herdr popup
  herdr-spark config                       print the config file path and current values
  herdr-spark config set <key> <value>     change one setting
  herdr-spark playground [--setup]         interactive test bench (--setup builds demo tabs)
  herdr-spark install-shim [dir]           make plain `herdr agent prompt` calls draw sparks
                                           (dir: a PATH entry before the real herdr; auto-picked)
  herdr-spark uninstall-shim [dir]

<from>/<to>: a live agent name, a pane id (w1:p3), \".\" for the calling pane, or
ws:<name> for a workspace. A receiver on another tab gets the spark at its tab
in the tab bar; one in another workspace at its row in the sidebar.

Environment:
  SPARK_CONFIG   settings file (default: Herdr's plugin config dir, config.toml)
  SPARK_SESSION  Herdr session to draw on (default: from HERDR_SOCKET_PATH)
  SPARK_HERDR    herdr command (default: herdr)
  SPARK_LOG      append timing measurements as JSON lines
  SPARK_SLOWMO   extra duration multiplier (for screen recordings)
  SPARK_OFF      set to disable the shim";

/// Who a spark comes from or goes to, before we know where it shows on screen.
#[derive(Default)]
struct Who {
    pane: Option<String>,
    agent: Option<String>,
    workspace: Option<String>,
    /// an agent running outside Herdr (see `background_check`)
    background: bool,
}

fn find_workspace(snap: &Value, want: &str) -> Option<String> {
    let ws = snap["workspaces"].as_array()?;
    let id = |w: &Value| w["workspace_id"].as_str().map(String::from);
    let label = |w: &Value| w["label"].as_str().unwrap_or("").to_string();
    ws.iter()
        .find(|w| w["workspace_id"].as_str() == Some(want) || label(w) == want)
        .or_else(|| ws.iter().find(|w| label(w).starts_with(want)))
        .and_then(id)
}

fn is_background(name: &str, cfg: &Config) -> bool {
    let mut cmd = cfg.background_check.split_whitespace();
    let Some(exe) = cmd.next() else { return false };
    std::process::Command::new(exe)
        .args(cmd)
        .arg(name)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// A pane moved to another workspace gets a new id; its processes keep the
/// old one in HERDR_PANE_ID, which Herdr still resolves for them.
fn current_pane_id(id: &str, snap: &Value) -> String {
    let known = snap["panes"]
        .as_array()
        .is_some_and(|ps| ps.iter().any(|p| p["pane_id"].as_str() == Some(id)));
    if known {
        return id.to_string();
    }
    herdr::call(&["pane", "get", id])
        .ok()
        .and_then(|v| v["pane"]["pane_id"].as_str().map(String::from))
        .unwrap_or_else(|| id.to_string())
}

fn resolve(who: &str, snap: &Value, cfg: &Config) -> Result<Who, String> {
    if who == "." || who == "self" {
        let p = std::env::var("HERDR_PANE_ID")
            .map_err(|_| "'.' needs HERDR_PANE_ID (run inside a Herdr pane)".to_string())?;
        return Ok(Who {
            pane: Some(current_pane_id(&p, snap)),
            ..Default::default()
        });
    }
    if let Some(w) = who.strip_prefix("ws:") {
        return Ok(Who {
            workspace: Some(find_workspace(snap, w).ok_or(format!("no workspace {w}"))?),
            ..Default::default()
        });
    }
    if who.starts_with('w') && who.contains(":p") {
        return Ok(Who {
            pane: Some(current_pane_id(who, snap)),
            ..Default::default()
        });
    }
    let named = snap["agents"]
        .as_array()
        .and_then(|a| a.iter().find(|a| a["name"].as_str() == Some(who)))
        .and_then(|a| a["pane_id"].as_str());
    if let Some(p) = named {
        return Ok(Who {
            pane: Some(p.to_string()),
            agent: Some(who.to_string()),
            ..Default::default()
        });
    }
    if is_background(who, cfg) {
        return Ok(Who {
            agent: Some(who.to_string()),
            background: true,
            ..Default::default()
        });
    }
    let a = herdr::call(&["agent", "get", who])?;
    let pid = a["agent"]["pane_id"].as_str().ok_or("agent has no pane")?;
    Ok(Who {
        pane: Some(pid.to_string()),
        agent: Some(who.to_string()),
        ..Default::default()
    })
}

/// Where an end shows on screen.
#[derive(Clone, Debug, PartialEq)]
enum Place {
    /// a pane of the tab on screen
    Pane(String),
    /// another tab of the workspace on screen: its tab in the tab bar
    Tab(String),
    /// another workspace: its row in the sidebar
    Workspace(String),
    /// a pane in another workspace: its agent's row in the sidebar's agent list
    /// (grouped by herdr-groups / herdr-gruplu), else the workspace's row
    Agent(String, String),
    Nowhere,
}

struct View<'a> {
    snap: &'a Value,
    tab: String,
    workspace: String,
}

impl View<'_> {
    /// Herdr shows a workspace's git branch under its name when the root pane of
    /// its first tab is inside a git repository.
    fn shows_branch(&self, ws: &Value) -> bool {
        let id = ws["workspace_id"].as_str();
        let tab = self.snap["tabs"]
            .as_array()
            .and_then(|ts| ts.iter().find(|t| t["workspace_id"].as_str() == id))
            .and_then(|t| t["tab_id"].as_str());
        let root = self.snap["layouts"]
            .as_array()
            .and_then(|ls| ls.iter().find(|l| l["tab_id"].as_str() == tab))
            .and_then(|l| l["panes"][0]["pane_id"].as_str());
        let pane = self.snap["panes"]
            .as_array()
            .and_then(|ps| ps.iter().find(|p| p["pane_id"].as_str() == root));
        let Some(p) = pane else { return false };
        let cwd = p["foreground_cwd"]
            .as_str()
            .or_else(|| p["cwd"].as_str())
            .unwrap_or("");
        std::path::Path::new(cwd)
            .ancestors()
            .any(|d| d.join(".git").exists())
    }

    fn place(&self, w: &Who, cfg: &Config) -> Place {
        if w.background {
            return find_workspace(self.snap, &cfg.background_workspace)
                .filter(|_| !cfg.background_workspace.is_empty())
                .map(Place::Workspace)
                .unwrap_or(Place::Nowhere);
        }
        if let Some(ws) = &w.workspace {
            return Place::Workspace(ws.clone());
        }
        let Some(pid) = &w.pane else {
            return Place::Nowhere;
        };
        let pane = self.snap["panes"]
            .as_array()
            .and_then(|ps| ps.iter().find(|p| p["pane_id"].as_str() == Some(pid)));
        let Some(p) = pane else {
            return Place::Nowhere;
        };
        let (tab, ws) = (
            p["tab_id"].as_str().unwrap_or(""),
            p["workspace_id"].as_str().unwrap_or(""),
        );
        if tab == self.tab {
            Place::Pane(pid.clone())
        } else if ws == self.workspace {
            Place::Tab(tab.to_string())
        } else {
            Place::Agent(pid.clone(), ws.to_string())
        }
    }

    /// The tab or sidebar row standing for a hidden place, laid out the way
    /// Herdr draws its chrome: tabs as "  name  " one cell apart; the sidebar
    /// either expanded (rows from the third line, name at column 3) or
    /// collapsed to a narrow strip ("N ·" from the first line).
    fn chip(&self, place: &Place, scr: Screen, scene: &Scene) -> Option<Chip> {
        match place {
            Place::Tab(id) => {
                let mut x = 0;
                for t in self.snap["tabs"].as_array()? {
                    if t["workspace_id"].as_str() != Some(&self.workspace) {
                        continue;
                    }
                    let label = t["label"].as_str().unwrap_or("");
                    let w = label.chars().count() as i32;
                    if t["tab_id"].as_str() == Some(id) {
                        if x + w + 4 > scene.area_w {
                            return None; // scrolled out of the tab bar
                        }
                        return Some(Chip {
                            x,
                            y: -scr.yo,
                            text: format!("  {label}  "),
                            fg: (130, 140, 180),
                            bg: Some((68, 71, 90)),
                            node: (x + 2 + w / 2, 0),
                            top: true,
                        });
                    }
                    x += w + 5;
                }
                None
            }
            Place::Workspace(id) => {
                if scr.xo < 2 {
                    return None; // no sidebar
                }
                let wss = self.snap["workspaces"].as_array()?;
                let k = wss
                    .iter()
                    .position(|w| w["workspace_id"].as_str() == Some(id))?
                    as i32;
                let selected = *id == self.workspace;
                let (text, x, row, fg) = if scr.xo <= 6 {
                    (format!("{} ", k + 1), -scr.xo, k, (98, 114, 164))
                } else {
                    let label = wss[k as usize]["label"].as_str().unwrap_or("");
                    // the name and the blank cells up to the separator, so the light
                    // flows in from the gap
                    let room = (scr.xo - 4).max(1) as usize;
                    let name: String = label.chars().take(room).collect();
                    let text = format!("{name:<room$}");
                    // a workspace whose first pane sits in a git repository shows its
                    // branch on a second line
                    let above: i32 = wss[..k as usize]
                        .iter()
                        .map(|w| 1 + self.shows_branch(w) as i32)
                        .sum();
                    (text, 3 - scr.xo, 2 + above, (210, 210, 220))
                };
                if scr.xo > 6 && row > (scr.rows - 1) / 2 - 1 {
                    return None; // below the visible part of the list
                }
                let y = row - scr.yo;
                Some(Chip {
                    x,
                    y,
                    text,
                    fg: if selected { (248, 248, 242) } else { fg },
                    bg: if selected { Some((55, 60, 82)) } else { None },
                    node: (0, y.clamp(0, scene.area_h)),
                    top: false,
                })
            }
            Place::Agent(pane, ws) => self
                .agent_chip(pane, scr, scene)
                .or_else(|| self.chip(&Place::Workspace(ws.clone()), scr, scene)),
            _ => None,
        }
    }

    /// The sidebar's agent list in display order. Herdr sorts it by the view a
    /// plugin sets: herdr-groups sorts by the `$gg` token, then (when following
    /// messages) by latest state change, then by `$gk`; herdr-gruplu by `$gk`.
    /// Without either, the order is Herdr's own and not known here.
    fn agent_rows(&self) -> Vec<&Value> {
        let Some(all) = self.snap["agents"].as_array() else {
            return vec![];
        };
        let tok = |a: &Value, k: &str| a["tokens"][k].as_str().map(String::from);
        let has_gg = all.iter().any(|a| tok(a, "gg").is_some());
        if !has_gg && !all.iter().any(|a| tok(a, "gk").is_some()) {
            return vec![];
        }
        let (follow, only_current) = if has_gg {
            groups_settings()
        } else {
            (false, false)
        };
        let mut v: Vec<&Value> = all
            .iter()
            .filter(|a| !only_current || a["workspace_id"].as_str() == Some(&self.workspace))
            .collect();
        let key = |a: &Value, k: &str| tok(a, k).unwrap_or_else(|| "\u{10FFFF}".into());
        v.sort_by(|a, b| {
            key(a, "gg")
                .cmp(&key(b, "gg"))
                .then_with(|| {
                    if follow {
                        b["state_change_seq"]
                            .as_i64()
                            .cmp(&a["state_change_seq"].as_i64())
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
                .then_with(|| key(a, "gk").cmp(&key(b, "gk")))
        });
        v
    }

    /// An agent's row in the expanded sidebar's agent list: "● name · tab",
    /// the list starting four lines below the middle of the screen.
    fn agent_chip(&self, pane: &str, scr: Screen, scene: &Scene) -> Option<Chip> {
        if scr.xo <= 6 {
            return None; // collapsed sidebar: no agent list
        }
        let rows = self.agent_rows();
        let k = rows
            .iter()
            .position(|a| a["pane_id"].as_str() == Some(pane))? as i32;
        let row = (scr.rows - 1) / 2 + 4 + k;
        if row > scr.rows - 2 {
            return None; // scrolled below the list's visible part
        }
        let a = rows[k as usize];
        let tok = |n: &str| a["tokens"][n].as_str().filter(|s| !s.is_empty());
        let room = (scr.xo - 4).max(1) as usize;
        let (x, text) = match (a["agent"].as_str(), tok("uyku")) {
            // an agent put to sleep by herdr-uyku: "z name" where the dot would be
            (Some("letta"), Some(z)) => (1, ellipsize(z, room + 2)),
            _ => {
                let name = a["name"]
                    .as_str()
                    .or_else(|| a["agent"].as_str())
                    .unwrap_or("?");
                let n = name.chars().count();
                // Herdr shares the row between the name and " · tab"
                let width = match tok("tabk") {
                    Some(tab) if n + 3 + tab.chars().count() > room => {
                        let avail = room.saturating_sub(3);
                        avail
                            .div_ceil(2)
                            .max(avail.saturating_sub(tab.chars().count()))
                    }
                    _ => room,
                };
                (3, ellipsize(name, width))
            }
        };
        let y = row - scr.yo;
        Some(Chip {
            x: x - scr.xo,
            y,
            text,
            fg: (210, 210, 220),
            bg: None,
            node: (0, y.clamp(0, scene.area_h)),
            top: false,
        })
    }
}

fn ellipsize(s: &str, width: usize) -> String {
    if s.chars().count() <= width {
        return s.to_string();
    }
    let mut out: String = s.chars().take(width.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// herdr-groups' `follow_messages` (default on) and `only_current_group` (off).
fn groups_settings() -> (bool, bool) {
    let base = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| s.starts_with('/'))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config")
        });
    let doc = std::fs::read_to_string(base.join("herdr/plugins/config/herdr-groups/config.toml"))
        .ok()
        .and_then(|s| s.parse::<toml_edit::DocumentMut>().ok());
    let get = |k: &str, d: bool| {
        doc.as_ref()
            .and_then(|d| d.get(k))
            .and_then(|v| v.as_bool())
            .unwrap_or(d)
    };
    (
        get("follow_messages", true),
        get("only_current_group", false),
    )
}

fn deliver(w: &Who, msg: &str) -> Result<(), String> {
    match (&w.agent, &w.pane) {
        (Some(a), Some(_)) => herdr::run_raw(&["agent", "prompt", a, msg]).map(|_| ()),
        (None, Some(p)) => {
            herdr::run_raw(&["pane", "send-text", p, msg])?;
            herdr::run_raw(&["pane", "send-keys", p, "enter"]).map(|_| ())
        }
        _ => {
            Err("this receiver is not a Herdr pane: the spark was drawn, nothing delivered".into())
        }
    }
}

fn spark(cmd: &str, args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err(USAGE.into());
    }
    let cfg = Config::load();
    let slow = std::env::var("SPARK_SLOWMO")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(1.0)
        * cfg.duration;
    let t0 = Instant::now();
    let snap = herdr::call(&["api", "snapshot"])?["snapshot"].clone();
    let view = View {
        snap: &snap,
        tab: snap["focused_tab_id"].as_str().unwrap_or("").to_string(),
        workspace: snap["focused_workspace_id"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    };
    let src = resolve(&args[0], &snap, &cfg)?;
    let dst = resolve(&args[1], &snap, &cfg)?;
    let (sp, dp) = (view.place(&src, &cfg), view.place(&dst, &cfg));
    let layout = snap["layouts"]
        .as_array()
        .and_then(|l| l.iter().find(|l| l["tab_id"].as_str() == Some(&view.tab)))
        .cloned()
        .unwrap_or(Value::Null);
    let mut labels = HashMap::new();
    for p in snap["panes"].as_array().into_iter().flatten() {
        if p["tab_id"].as_str() == Some(&view.tab) {
            if let (Some(id), Some(l)) = (p["pane_id"].as_str(), p["label"].as_str()) {
                labels.insert(id.to_string(), l.to_string());
            }
        }
    }
    let mut scene = Scene::new(&layout, labels, cfg.border, cfg.focus);
    let zoomed = layout["zoomed"].as_bool().unwrap_or(false);
    let mut log = json!({
        "src": args[0], "dst": args[1], "from": format!("{sp:?}"), "to": format!("{dp:?}"),
        "zoomed": zoomed, "prep_ms": t0.elapsed().as_secs_f64() * 1000.0,
        "start_unix_ms": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
    });
    let clients = if dp == Place::Nowhere || scene.panes.is_empty() {
        vec![]
    } else {
        herdr::local_clients(&herdr::session_name()?)
    };
    let mut painter = Painter::new(&clients, scene.area_w, scene.area_h);
    log["clients"] = json!(painter.clients());
    if let Some(scr) = painter.screen() {
        if scr.xo > 0 {
            scene.sep = Some(cfg.sep);
        }
        let end = |p: &Place| match p {
            Place::Pane(id) => Some(End::Pane(id.clone())),
            other => view.chip(other, scr, &scene).map(End::Chip),
        };
        if let Some(to) = end(&dp) {
            // an unknown sender comes in from the sidebar edge, level with the receiver
            let from = end(&sp).unwrap_or_else(|| {
                let y = match &to {
                    End::Pane(id) => scene.panes[id].center().1 as i32,
                    End::Chip(c) => c.node.1,
                };
                End::Chip(Chip {
                    x: 0,
                    y: 0,
                    text: String::new(),
                    fg: cfg.border,
                    bg: None,
                    node: (0, y),
                    top: false,
                })
            });
            let path = if zoomed {
                vec![]
            } else {
                scene.plan_ends(&from, &to, &cfg.exit, &cfg.enter)
            };
            if cmd == "path" {
                log["path"] = json!(path);
                log["chip"] = json!(match &to {
                    End::Chip(c) =>
                        json!({"x": c.x, "y": c.y, "text": c.text, "node": [c.node.0, c.node.1]}),
                    _ => Value::Null,
                });
                println!("{log}");
                return Ok(());
            }
            let content = match &to {
                End::Pane(id) => {
                    let rect: Rect = scene.panes[id];
                    match herdr::run_raw(&[
                        "pane", "read", id, "--source", "visible", "--format", "ansi",
                    ]) {
                        Ok(t) => Content::parse(&t, rect),
                        Err(_) => Content::unknown(rect), // unknown content: draw nothing inside
                    }
                }
                End::Chip(_) => Content::unknown(Rect {
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 0,
                }),
            };
            let st = anim::animate(&scene, &path, &to, &mut painter, &content, &cfg, slow);
            log["bytes"] = json!(painter.bytes);
            log["write_failed"] = json!(painter.failed);
            log["path_edges"] = json!(st.path_edges);
            log["travel_ms"] = json!(st.travel_ms);
            log["burst_ms"] = json!(st.burst_ms);
            log["anim_total_ms"] = json!(st.total_ms);
            log["frames"] = json!(st.frames);
        }
    }
    painter.finish(); // Herdr repaints from its own model: nothing is left behind
    if cmd == "path" {
        println!("{log}");
        return Ok(());
    }
    let mut res = Ok(());
    if cmd == "send" {
        let t = Instant::now();
        res = deliver(&dst, &args[2..].join(" "));
        log["deliver_ms"] = json!(t.elapsed().as_secs_f64() * 1000.0);
    }
    log["total_ms"] = json!(t0.elapsed().as_secs_f64() * 1000.0);
    shim::release_lock_if_asked();
    if let Ok(p) = std::env::var("SPARK_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
        {
            let _ = writeln!(f, "{log}");
        }
    }
    res
}

/// Open the settings screen as a centred Herdr popup (used by the plugin action).
fn open_settings() -> Result<(), String> {
    herdr::run_raw(&[
        "plugin",
        "pane",
        "open",
        "--plugin",
        config::PLUGIN_ID,
        "--entrypoint",
        "settings",
        "--placement",
        "popup",
        "--width",
        "68",
        "--height",
        "34",
        "--focus",
    ])
    .map(|_| ())
}

fn config_cmd(args: &[String]) -> Result<(), String> {
    let mut cfg = config::load_value();
    match args.first().map(String::as_str) {
        None => {
            println!("# {}", config::config_path().display());
            for (k, _, help) in config::schema() {
                println!("{k:<13} = {:<12} # {help}", cfg[k].to_string());
            }
            Ok(())
        }
        Some("set") if args.len() == 3 => {
            let (k, raw) = (args[1].as_str(), args[2].as_str());
            let def = config::schema()
                .into_iter()
                .find(|(n, _, _)| *n == k)
                .ok_or_else(|| format!("unknown setting: {k}"))?
                .1;
            let v = match def {
                Value::Bool(_) => json!(matches!(raw, "true" | "on" | "yes" | "1")),
                Value::Number(n) if n.is_i64() => {
                    json!(raw.parse::<i64>().map_err(|e| e.to_string())?)
                }
                Value::Number(_) => json!(raw.parse::<f64>().map_err(|e| e.to_string())?),
                _ => json!(raw),
            };
            cfg.insert(k.to_string(), v);
            config::save_value(&cfg).map_err(|e| e.to_string())?;
            println!("{k} = {}", cfg[k]);
            Ok(())
        }
        _ => Err("usage: herdr-spark config [set <key> <value>]".into()),
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    let cmd = argv.get(1).map(String::as_str).unwrap_or("");
    let rest: Vec<String> = argv.iter().skip(2).cloned().collect();
    let res = match cmd {
        "send" | "zap" | "path" => spark(cmd, &rest),
        "playground" => playground::run(&rest, false),
        "settings" => playground::run(&rest, true),
        "open-settings" => open_settings(),
        "config" => config_cmd(&rest),
        "shim" => shim::run(&rest),
        "refresh-shim" => shim::refresh(),
        "install-shim" => shim::install(rest.first()),
        "uninstall-shim" => shim::uninstall(rest.first()),
        _ => Err(USAGE.into()),
    };
    if let Err(e) = res {
        eprintln!("{e}");
        std::process::exit(2);
    }
}
