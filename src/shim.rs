//! Optional transparent `herdr` shim, so plain `herdr agent prompt` calls draw sparks.
//!
//! `install-shim <dir>` writes a tiny shell script `<dir>/herdr` (put `<dir>` before
//! the real herdr on PATH) and keeps a stable copy of this binary in
//! `~/.local/share/herdr-spark/bin`. The script runs the copy when it exists and
//! otherwise falls straight through to the real herdr, so it can never break the
//! `herdr` command, even after the plugin is updated or removed. The plugin's
//! startup hook (`refresh-shim`) keeps the copy in sync with the installed version.

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MARKER: &str = "# herdr-spark shim";

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn is_our_script(p: &Path) -> bool {
    std::fs::read_to_string(p)
        .map(|s| s.contains(MARKER))
        .unwrap_or(false)
}

/// Stable home of the binary the shim runs: `$XDG_DATA_HOME` or `~/.local/share`.
fn stable_binary() -> PathBuf {
    let base = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|s| s.starts_with('/'))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".local/share")
        });
    base.join("herdr-spark/bin/herdr-spark")
}

/// The real herdr: SPARK_REAL_HERDR, else HERDR_BIN_PATH (set by Herdr in every
/// pane), else the first `herdr` on PATH that is not one of our shim scripts.
pub fn real_herdr() -> Option<PathBuf> {
    let ok = |p: &Path| p.is_file() && !is_our_script(p);
    for var in ["SPARK_REAL_HERDR", "HERDR_BIN_PATH"] {
        if let Ok(v) = std::env::var(var) {
            let p = PathBuf::from(&v);
            if !v.is_empty() && ok(&p) {
                return Some(p);
            }
        }
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join("herdr"))
        .find(|p| ok(p))
}

/// Agent-to-agent message calls and their target argument.
fn message_target(args: &[String]) -> Option<&str> {
    let a = |i: usize| args.get(i).map(String::as_str);
    match (a(0), a(1)) {
        (Some("agent"), Some("prompt"))
        | (Some("pane"), Some("send-text"))
        | (Some("pane"), Some("run")) => a(2).filter(|t| !t.starts_with('-')),
        _ => None,
    }
}

/// Up to SLOTS sparks at once (a fan-out of messages draws them all); each slot is
/// a lock directory, considered stale after 5 seconds. Returns the slot taken.
const SLOTS: usize = 6;
fn take_lock() -> Option<usize> {
    for i in 0..SLOTS {
        let dir = std::env::temp_dir().join(format!("herdr-spark.lock.{i}"));
        if std::fs::create_dir(&dir).is_ok() {
            return Some(i);
        }
        let stale = std::fs::metadata(&dir)
            .and_then(|m| m.modified())
            .map(|t| t.elapsed().map(|e| e.as_secs() >= 5).unwrap_or(true))
            .unwrap_or(true);
        if stale {
            let _ = std::fs::remove_dir(&dir);
            if std::fs::create_dir(&dir).is_ok() {
                return Some(i);
            }
        }
    }
    None
}

pub fn release_lock_if_asked() {
    if let Ok(slot) = std::env::var("SPARK_UNLOCK") {
        let _ = std::fs::remove_dir(std::env::temp_dir().join(format!("herdr-spark.lock.{slot}")));
    }
}

/// `herdr-spark shim <real-herdr> <args...>`: called by the shim script. Starts a
/// background spark for message commands, then becomes the real herdr.
pub fn run(args: &[String]) -> ! {
    let (real, rest) = match args.split_first() {
        Some((r, rest)) if Path::new(r).is_file() => (PathBuf::from(r), rest),
        Some((_, rest)) => match real_herdr() {
            Some(r) => (r, rest),
            None => fail("cannot find the real herdr binary (set SPARK_REAL_HERDR)"),
        },
        None => fail("usage: herdr-spark shim <real-herdr> <args...>"),
    };
    if std::env::var_os("SPARK_OFF").is_none() {
        if let (Ok(from), Some(to)) = (std::env::var("HERDR_PANE_ID"), message_target(rest)) {
            if let (false, true, Some(slot)) = (from.is_empty(), from != to, take_lock()) {
                if let Ok(me) = std::env::current_exe() {
                    // background spark; it releases the lock when done
                    let _ = Command::new(me)
                        .arg0("herdr-spark")
                        .args(["zap", &from, to])
                        .env("SPARK_HERDR", &real)
                        .env("SPARK_UNLOCK", slot.to_string())
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn();
                }
            }
        }
    }
    let err = Command::new(&real).arg0("herdr").args(rest).exec();
    fail(&format!("exec {}: {err}", real.display()));
}

fn fail(msg: &str) -> ! {
    eprintln!("herdr-spark shim: {msg}");
    std::process::exit(127);
}

/// Copy this binary to its stable location (atomic rename, safe while running).
fn copy_self_to_stable() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let dst = stable_binary();
    if same_file(&me, &dst) {
        return Ok(dst);
    }
    let dir = dst.parent().unwrap();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(".herdr-spark.new");
    std::fs::copy(&me, &tmp).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &dst).map_err(|e| e.to_string())?;
    Ok(dst)
}

fn sh_quote(p: &Path) -> String {
    format!("'{}'", p.display().to_string().replace('\'', r"'\''"))
}

/// First writable PATH directory that comes before the real herdr's directory.
fn auto_dir(real: &Path) -> Option<PathBuf> {
    let real_dir = real.parent()?.canonicalize().ok()?;
    for d in std::env::split_paths(&std::env::var_os("PATH")?) {
        let Ok(c) = d.canonicalize() else { continue };
        if c == real_dir {
            return None; // reached the real herdr: nothing earlier is usable
        }
        let probe = d.join(".herdr-spark-probe");
        if std::fs::write(&probe, b"").is_ok() {
            let _ = std::fs::remove_file(&probe);
            let h = d.join("herdr");
            if !h.exists() || is_our_script(&h) {
                return Some(d);
            }
        }
    }
    None
}

/// Directory holding our shim script on PATH, if any.
fn installed_dir() -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).find(|d| is_our_script(&d.join("herdr")))
}

pub fn install(dir: Option<&String>) -> Result<(), String> {
    let dir = match dir {
        Some(d) => PathBuf::from(d),
        None => {
            let real =
                real_herdr().ok_or("cannot find the real herdr on PATH (set SPARK_REAL_HERDR)")?;
            auto_dir(&real).ok_or_else(|| {
                format!(
                    "no writable directory comes before {} on PATH.\n\
                     Create one, e.g. mkdir -p ~/.local/share/herdr-spark/shim, put it first on PATH,\n\
                     then run: herdr-spark install-shim ~/.local/share/herdr-spark/shim",
                    real.parent().map(|p| p.display().to_string()).unwrap_or_default()
                )
            })?
        }
    };
    let script = dir.join("herdr");
    if (script.exists() || script.is_symlink()) && !is_our_script(&script) {
        return Err(format!(
            "{} already exists and is not our shim; not touching it",
            script.display()
        ));
    }
    let real = real_herdr().ok_or("cannot find the real herdr on PATH (set SPARK_REAL_HERDR)")?;
    if same_file(&real, &script) {
        return Err(
            "the shim would replace the real herdr itself; pick a different directory".into(),
        );
    }
    let spark = copy_self_to_stable()?;
    let body = format!(
        "#!/bin/sh\n{MARKER}: draws a spark when agents message each other, then runs the real herdr.\n\
         # Remove with: herdr-spark uninstall-shim {dir}\n\
         spark={spark}\nreal={real}\n\
         if [ -z \"$SPARK_OFF\" ] && [ -x \"$spark\" ]; then exec \"$spark\" shim \"$real\" \"$@\"; fi\n\
         exec \"$real\" \"$@\"\n",
        dir = dir.display(),
        spark = sh_quote(&spark),
        real = sh_quote(&real),
    );
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut f = std::fs::File::create(&script).map_err(|e| e.to_string())?;
    f.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;
    // also put the `herdr-spark` command itself on PATH
    let cmd = dir.join("herdr-spark");
    if !cmd.exists() || is_our_script(&cmd) {
        let body = format!(
            "#!/bin/sh\n{MARKER}: the herdr-spark command.\nexec {} \"$@\"\n",
            sh_quote(&spark)
        );
        std::fs::write(&cmd, body).map_err(|e| e.to_string())?;
        std::fs::set_permissions(&cmd, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    println!("installed shim: {}", script.display());
    println!("  runs:      {}", spark.display());
    println!("  real herdr: {}", real.display());
    Ok(())
}

pub fn uninstall(dir: Option<&String>) -> Result<(), String> {
    let dir = match dir {
        Some(d) => PathBuf::from(d),
        None => installed_dir().ok_or("no herdr-spark shim found on PATH")?,
    };
    let script = dir.join("herdr");
    if !is_our_script(&script) {
        return Err(format!(
            "{} is not our shim; not touching it",
            script.display()
        ));
    }
    std::fs::remove_file(&script).map_err(|e| e.to_string())?;
    if is_our_script(&dir.join("herdr-spark")) {
        let _ = std::fs::remove_file(dir.join("herdr-spark"));
    }
    let _ = std::fs::remove_dir_all(stable_binary().parent().unwrap().parent().unwrap());
    println!("removed {}", script.display());
    Ok(())
}

/// Startup hook: if the shim is in use, refresh its binary copy to this version.
pub fn refresh() -> Result<(), String> {
    if stable_binary().exists() {
        copy_self_to_stable()?;
    }
    Ok(())
}
