//! Runs commands in bubblewrap: no home folder, no session bus or keyring, no network unless asked.
use anyhow::{bail, Context, Result};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, io::AsyncWriteExt, process::Command};

pub struct Output {
    pub code: i32,
    pub text: String,
}

pub fn available() -> bool {
    // Self-development runs the test suite inside the sandbox, where a second one cannot start.
    cfg!(target_os = "linux") && std::env::var_os("VELATURA_NESTED").is_none() && crate::tools::which("bwrap").is_some()
}

/// `rw` folders are writable, `ro` folders readable; both appear at their real path.
pub fn wrap(argv: &[String], cwd: &Path, rw: &[&Path], ro: &[&Path], network: bool) -> Result<Command> {
    if !available() {
        bail!("bubblewrap is not installed, so sandboxed commands cannot run (install the 'bubblewrap' package)");
    }
    let mut c = Command::new("bwrap");
    c.args(["--unshare-all", "--die-with-parent", "--new-session", "--clearenv", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
    c.args(["--ro-bind", "/usr", "/usr", "--ro-bind", "/etc", "/etc"]);
    for d in ["/bin", "/sbin", "/lib", "/lib64"] {
        if let Ok(target) = std::fs::read_link(d) {
            c.arg("--symlink").arg(target).arg(d);
        } else if Path::new(d).exists() {
            c.args(["--ro-bind", d, d]);
        }
    }
    if network {
        c.args(["--share-net", "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve"]);
    }
    for p in ro {
        c.arg("--ro-bind").arg(p).arg(p);
    }
    for p in rw {
        c.arg("--bind").arg(p).arg(p);
    }
    c.args(["--setenv", "PATH", "/usr/local/bin:/usr/bin:/bin", "--setenv", "HOME", "/tmp", "--setenv", "LANG", "C.UTF-8", "--chdir"]);
    c.arg(cwd).arg("--").args(argv);
    Ok(c)
}

/// Runs to completion with a time limit, capturing at most 200 kB of combined output.
pub async fn run(mut c: Command, stdin: Option<&str>, limit: Duration) -> Result<Output> {
    c.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = c.spawn().context("starting the command")?;
    if let (Some(text), Some(mut pipe)) = (stdin.map(str::to_owned), child.stdin.take()) {
        tokio::spawn(async move {
            let _ = pipe.write_all(text.as_bytes()).await;
        });
    }
    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let work = async {
        let (a, b, status) = tokio::join!(drain(out), drain(err), child.wait());
        anyhow::Ok((a?, b?, status?))
    };
    let (a, b, status) = tokio::time::timeout(limit, work).await.map_err(|_| anyhow::anyhow!("timed out after {} s", limit.as_secs()))??;
    let mut text = a;
    if !b.trim().is_empty() {
        text.push_str(if text.is_empty() { "" } else { "\n[stderr]\n" });
        text.push_str(&b);
    }
    Ok(Output { code: status.code().unwrap_or(-1), text })
}

/// Keeps reading past the cap so the child never blocks on a full pipe.
async fn drain(mut r: impl AsyncReadExt + Unpin) -> Result<String> {
    let (mut kept, mut buf) = (Vec::new(), [0u8; 8192]);
    loop {
        let n = r.read(&mut buf).await?;
        if n == 0 {
            return Ok(String::from_utf8_lossy(&kept).into_owned());
        }
        if kept.len() < 200_000 {
            kept.extend_from_slice(&buf[..n]);
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    async fn sh(script: &str, dir: &Path) -> Output {
        let c = wrap(&["sh".into(), "-c".into(), script.into()], dir, &[dir], &[], false).unwrap();
        run(c, None, Duration::from_secs(20)).await.unwrap()
    }

    #[tokio::test]
    async fn isolates_home_bus_and_network() {
        if !available() {
            eprintln!("skipped: bwrap missing");
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let home = std::env::var("HOME").unwrap();
        assert_eq!(sh("echo hi > f && cat f", d.path()).await.text.trim(), "hi");
        assert_ne!(sh(&format!("ls {home}/.ssh {home}/.config"), d.path()).await.code, 0, "home must be hidden");
        assert_eq!(sh("echo \"[$DBUS_SESSION_BUS_ADDRESS]\"; ls /run/user 2>/dev/null | wc -l", d.path()).await.text.trim(), "[]\n0");
        assert_ne!(sh("touch /usr/x", d.path()).await.code, 0);
        assert_eq!(sh("grep -c : /proc/net/dev", d.path()).await.text.trim(), "1", "only loopback");
    }
}
