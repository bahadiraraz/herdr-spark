//! Talking to Herdr through its CLI, finding local clients and their ttys.

use serde_json::Value;
use std::process::Command;

/// The herdr command to call (SPARK_HERDR, default "herdr").
pub fn herdr_cmd() -> Vec<String> {
    let s = std::env::var("SPARK_HERDR").unwrap_or_default();
    let v: Vec<String> = s.split_whitespace().map(String::from).collect();
    if v.is_empty() {
        vec!["herdr".into()]
    } else {
        v
    }
}

pub fn run_raw(args: &[&str]) -> Result<String, String> {
    let cmd = herdr_cmd();
    let out = Command::new(&cmd[0])
        .args(&cmd[1..])
        .args(args)
        .output()
        .map_err(|e| format!("cannot run herdr: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(if out.stderr.is_empty() {
            &out.stdout
        } else {
            &out.stderr
        });
        return Err(format!("herdr {}: {}", args.join(" "), err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn call(args: &[&str]) -> Result<Value, String> {
    let s = run_raw(args)?;
    let v: Value = serde_json::from_str(&s).map_err(|e| format!("bad json from herdr: {e}"))?;
    Ok(v["result"].clone())
}

/// Which Herdr session to draw on: SPARK_SESSION, else derived from HERDR_SOCKET_PATH.
/// Refuses to guess when neither is set, so a stray shell can never draw on the wrong session.
pub fn session_name() -> Result<String, String> {
    if let Ok(s) = std::env::var("SPARK_SESSION") {
        if !s.is_empty() {
            return Ok(s);
        }
    }
    let sp = std::env::var("HERDR_SOCKET_PATH").unwrap_or_default();
    if sp.is_empty() {
        return Err(
            "cannot tell which session to draw on: set SPARK_SESSION or HERDR_SOCKET_PATH".into(),
        );
    }
    if let Some(i) = sp.find("/sessions/") {
        let rest = &sp[i + "/sessions/".len()..];
        if let Some(name) = rest.strip_suffix("/herdr.sock") {
            if !name.contains('/') {
                return Ok(name.to_string());
            }
        }
    }
    let cmd = herdr_cmd();
    if let Some(i) = cmd.iter().position(|a| a == "--session") {
        if let Some(n) = cmd.get(i + 1) {
            return Ok(n.clone());
        }
    }
    Ok("default".into())
}

const SUBCMDS: &[&str] = &[
    "server",
    "api",
    "workspace",
    "worktree",
    "tab",
    "notification",
    "agent",
    "pane",
    "session",
    "integration",
    "plugin",
    "status",
    "update",
    "completion",
    "config",
    "channel",
    "machine",
];

fn is_terminal_path(p: &str) -> bool {
    p.starts_with("/dev/tty") || p.starts_with("/dev/pts/")
}

/// The terminal each process has on stdin: pid -> /dev/tty... or /dev/pts/N.
/// Linux reads /proc (lsof is often not installed); elsewhere lsof is used.
fn client_ttys(pids: &[&str]) -> std::collections::HashMap<String, String> {
    let mut ttys = std::collections::HashMap::new();
    if cfg!(target_os = "linux") {
        for pid in pids {
            if let Ok(t) = std::fs::read_link(format!("/proc/{pid}/fd/0")) {
                let t = t.display().to_string();
                if is_terminal_path(&t) {
                    ttys.insert(pid.to_string(), t);
                }
            }
        }
        return ttys;
    }
    let Ok(out) = Command::new("lsof")
        .args(["-a", "-p", &pids.join(","), "-d", "0", "-Fpn"])
        .output()
    else {
        return ttys;
    };
    let mut cur = String::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(p) = line.strip_prefix('p') {
            cur = p.to_string();
        } else if let Some(n) = line.strip_prefix('n') {
            if is_terminal_path(n) && !cur.is_empty() {
                ttys.insert(cur.clone(), n.to_string());
            }
        }
    }
    ttys
}

/// Local Herdr client processes attached to `session`: (pid, tty path).
/// `pgrep -a` matters: agents run inside Herdr, so the client is our own
/// ancestor and plain pgrep would hide it. lsof is much faster than ps.
pub fn local_clients(session: &str) -> Vec<(i32, String)> {
    let pg = Command::new("pgrep").args(["-a", "-lf", "herdr"]).output();
    let pg = match pg {
        Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(),
        Err(_) => return vec![],
    };
    let mut cands: Vec<(String, String)> = vec![];
    for line in pg.lines() {
        let mut it = line.splitn(2, ' ');
        let (pid, args) = match (it.next(), it.next()) {
            (Some(p), Some(a)) => (p.to_string(), a.to_string()),
            _ => continue,
        };
        let exe = args.split_whitespace().next().unwrap_or("");
        if std::path::Path::new(exe)
            .file_name()
            .map(|f| f == "herdr")
            .unwrap_or(false)
        {
            cands.push((pid, args));
        }
    }
    if cands.is_empty() {
        return vec![];
    }
    let ttys = client_ttys(&cands.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>());
    let mut res = vec![];
    for (pid, args) in cands {
        let tty = match ttys.get(&pid) {
            Some(t) => t.clone(),
            None => continue,
        };
        let mut rest: Vec<&str> = args.split_whitespace().skip(1).collect();
        let mut sess = "default".to_string();
        if let Some(i) = rest.iter().position(|a| *a == "--session") {
            sess = rest
                .get(i + 1)
                .map(|s| s.to_string())
                .unwrap_or_else(|| "default".into());
            rest.drain(i..(i + 2).min(rest.len()));
        }
        if rest
            .iter()
            .any(|r| SUBCMDS.contains(r) || *r == "--remote" || *r == "--machine")
        {
            continue;
        }
        if sess == session {
            if let Ok(p) = pid.parse() {
                res.push((p, tty));
            }
        }
    }
    res
}
