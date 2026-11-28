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
use geometry::{Rect, Scene};
use paint::{Content, Painter};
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

<from>/<to>: a live agent name or a pane id (w1:p3); \".\" is the calling pane.

Environment:
  SPARK_CONFIG   settings file (default: Herdr's plugin config dir, config.toml)
  SPARK_SESSION  Herdr session to draw on (default: from HERDR_SOCKET_PATH)
  SPARK_HERDR    herdr command (default: herdr)
  SPARK_LOG      append timing measurements as JSON lines
  SPARK_SLOWMO   extra duration multiplier (for screen recordings)
  SPARK_OFF      set to disable the shim";

fn resolve(who: &str) -> Result<(String, Option<String>), String> {
    if who == "." || who == "self" {
        return std::env::var("HERDR_PANE_ID")
            .map(|p| (p, None))
            .map_err(|_| "'.' needs HERDR_PANE_ID (run inside a Herdr pane)".to_string());
    }
    let is_id = who.starts_with('w') && who.contains(":p");
    if is_id {
        return Ok((who.to_string(), None));
    }
    let a = herdr::call(&["agent", "get", who])?;
    let pid = a["agent"]["pane_id"]
        .as_str()
        .ok_or("agent has no pane")?
        .to_string();
    Ok((pid, Some(who.to_string())))
}

pub struct Prepared {
    pub src: String,
    pub dst: String,
    pub dst_agent: Option<String>,
    pub scene: Scene,
    pub offscreen: Option<&'static str>,
    pub visible: bool,
    pub zoomed: bool,
}

fn prepare(src_who: &str, dst_who: &str, cfg: &Config) -> Result<Prepared, String> {
    let (src, _) = resolve(src_who)?;
    let (dst, dst_agent) = resolve(dst_who)?;
    let sp = herdr::call(&["pane", "get", &src])?["pane"].clone();
    let dp = herdr::call(&["pane", "get", &dst])?["pane"].clone();
    let lay = herdr::call(&["pane", "layout", "--pane", &dst])?;
    let lay = if lay.get("layout").is_some() {
        lay["layout"].clone()
    } else {
        lay
    };
    let snap = herdr::call(&["api", "snapshot"])?;
    let visible_tab = snap["snapshot"]["focused_tab_id"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let ws = dp["workspace_id"].as_str().unwrap_or("");
    let tab = dp["tab_id"].as_str().unwrap_or("").to_string();
    let mut labels = HashMap::new();
    if let Some(ps) = herdr::call(&["pane", "list", "--workspace", ws])?["panes"].as_array() {
        for p in ps {
            if p["tab_id"].as_str() == Some(&tab) {
                if let Some(l) = p["label"].as_str() {
                    labels.insert(
                        p["pane_id"].as_str().unwrap_or("").to_string(),
                        l.to_string(),
                    );
                }
            }
        }
    }
    let scene = Scene::new(&lay, labels, cfg.border, cfg.focus);
    let offscreen = if sp["tab_id"] != dp["tab_id"] {
        Some(if sp["workspace_id"] == dp["workspace_id"] {
            "tab"
        } else {
            "workspace"
        })
    } else {
        None
    };
    Ok(Prepared {
        src,
        dst,
        dst_agent,
        scene,
        offscreen,
        visible: tab == visible_tab,
        zoomed: lay["zoomed"].as_bool().unwrap_or(false),
    })
}

fn deliver(dst: &str, agent: &Option<String>, msg: &str) {
    match agent {
        Some(a) => {
            let _ = herdr::run_raw(&["agent", "prompt", a, msg]);
        }
        None => {
            let _ = herdr::run_raw(&["pane", "send-text", dst, msg]);
            let _ = herdr::run_raw(&["pane", "send-keys", dst, "enter"]);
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
    let pr = prepare(&args[0], &args[1], &cfg)?;
    let path = if pr.zoomed {
        vec![]
    } else {
        pr.scene
            .plan(&pr.src, &pr.dst, pr.offscreen, &cfg.exit, &cfg.enter)
    };
    let mut log = json!({
        "src": pr.src, "dst": pr.dst, "offscreen": pr.offscreen, "visible": pr.visible,
        "zoomed": pr.zoomed, "prep_ms": t0.elapsed().as_secs_f64() * 1000.0,
        "start_unix_ms": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
    });
    if cmd == "path" {
        log["path"] = json!(path);
        println!("{log}");
        return Ok(());
    }
    if pr.visible {
        let clients = herdr::local_clients(&herdr::session_name()?);
        let mut painter = Painter::new(&clients, pr.scene.area_w, pr.scene.area_h);
        log["clients"] = json!(painter.clients());
        if painter.clients() > 0 {
            let rect: Rect = pr.scene.panes[&pr.dst];
            let content = match herdr::run_raw(&[
                "pane", "read", &pr.dst, "--source", "visible", "--format", "ansi",
            ]) {
                Ok(t) => Content::parse(&t, rect),
                Err(_) => Content::unknown(rect), // unknown content: draw nothing inside the pane
            };
            let st = anim::animate(
                &pr.scene,
                &path,
                &pr.dst,
                &mut painter,
                &content,
                &cfg,
                slow,
            );
            log["bytes"] = json!(painter.bytes);
            log["write_failed"] = json!(painter.failed);
            painter.finish(); // Herdr repaints from its own model: nothing is left behind
            log["path_edges"] = json!(st.path_edges);
            log["travel_ms"] = json!(st.travel_ms);
            log["burst_ms"] = json!(st.burst_ms);
            log["anim_total_ms"] = json!(st.total_ms);
            log["frames"] = json!(st.frames);
        }
    }
    if cmd == "send" {
        let t = Instant::now();
        deliver(&pr.dst, &pr.dst_agent, &args[2..].join(" "));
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
    Ok(())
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
