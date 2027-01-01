//! File and shell tools, confined to the workspace and folders the user has added.
use crate::{core::{clip, new_id, Core}, sandbox, tools::untrusted};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{path::{Component, Path, PathBuf}, time::Duration};

const PRIVATE: [&str; 9] = [".ssh", ".gnupg", ".aws", ".password-store", ".mozilla", ".thunderbird", "kwalletd", "keyrings", ".netrc"];

pub fn expand(core: &Core, p: &str) -> PathBuf {
    let p = p.trim();
    if p == "~" || p.starts_with("~/") {
        return dirs::home_dir().unwrap_or_default().join(p.trim_start_matches('~').trim_start_matches('/'));
    }
    core.workspace.join(p)
}

/// Resolves a path, following symlinks, and refuses anything outside the allowed folders.
pub fn resolve(core: &Core, p: &str) -> Result<PathBuf> {
    let mut roots = vec![core.workspace.clone()];
    roots.extend(core.setting("file_roots").as_array().into_iter().flatten().filter_map(|r| Path::new(r.as_str()?).canonicalize().ok()));
    confine(&expand(core, p), &roots)
}

pub fn confine(path: &Path, roots: &[PathBuf]) -> Result<PathBuf> {
    if path.components().any(|c| c == Component::ParentDir) {
        bail!("paths may not contain '..'");
    }
    // The file may not exist yet: resolve the deepest folder that does.
    let (mut base, mut rest) = (path.to_path_buf(), Vec::new());
    while base.symlink_metadata().is_err() {
        rest.push(base.file_name().context("invalid path")?.to_owned());
        base = base.parent().context("invalid path")?.to_path_buf();
    }
    let mut full = base.canonicalize().with_context(|| format!("cannot open {}", base.display()))?;
    full.extend(rest.iter().rev());
    if !roots.iter().any(|r| full.starts_with(r)) {
        bail!("{} is outside the folders you may use; the user can add its folder in Settings > Files", full.display());
    }
    if full.components().any(|c| PRIVATE.iter().any(|p| c.as_os_str() == *p)) {
        bail!("{} holds credentials or private app data and is off limits", full.display());
    }
    Ok(full)
}

/// Moves a file or folder into the trash folder, or copies it there when `keep` is set.
fn stash(core: &Core, p: &Path, keep: bool) -> Result<PathBuf> {
    let dir = core.data.join("trash").join(format!("{}-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), new_id()));
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("origin.txt"), p.to_string_lossy().as_bytes())?;
    let to = dir.join(p.file_name().context("invalid path")?);
    if keep {
        std::fs::copy(p, &to)?;
    } else if std::fs::rename(p, &to).is_err() {
        // Another disk: let the system tool copy with attributes, and remove the original only after success.
        let ok = std::process::Command::new("cp").arg("-a").arg("--").arg(p).arg(&to).status()?.success();
        if !ok {
            bail!("could not move {} to the trash", p.display());
        }
        if p.is_dir() { std::fs::remove_dir_all(p)? } else { std::fs::remove_file(p)? }
    }
    Ok(to)
}

pub fn write(core: &Core, p: &Path, content: &str) -> Result<()> {
    if p.is_dir() {
        bail!("{} is a folder", p.display());
    }
    if p.exists() {
        stash(core, p, true)?;
    }
    std::fs::create_dir_all(p.parent().context("invalid path")?)?;
    let tmp = p.with_file_name(format!(".{}.tmp", new_id()));
    std::fs::write(&tmp, content)?;
    if let Ok(m) = std::fs::metadata(p) {
        let _ = std::fs::set_permissions(&tmp, m.permissions());
    }
    std::fs::rename(&tmp, p)?;
    core.changed("files");
    Ok(())
}

pub fn edited(text: &str, old: &str, new: &str) -> Result<String> {
    match text.matches(old).count() {
        _ if old.is_empty() => bail!("the passage to replace is empty"),
        1 => Ok(text.replacen(old, new, 1)),
        0 => bail!("the passage was not found; read the file again"),
        n => bail!("the passage occurs {n} times; include more surrounding text"),
    }
}

pub fn list(p: &Path) -> Result<Vec<Value>> {
    let mut v: Vec<Value> = std::fs::read_dir(p).with_context(|| format!("cannot open {}", p.display()))?.flatten().filter_map(|e| {
        let m = e.metadata().ok()?;
        let modified = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        Some(serde_json::json!({ "name": e.file_name().to_string_lossy(), "path": e.path(), "dir": m.is_dir(), "size": m.len(), "modified": modified }))
    }).collect();
    v.sort_by_key(|x| (x["dir"] != true, x["name"].as_str().unwrap_or("").to_lowercase()));
    Ok(v)
}

pub fn tool(core: &Core, name: &str, a: &Value) -> Result<String> {
    let s = |k: &str| a[k].as_str().unwrap_or("");
    match name {
        "file_list" => {
            let p = resolve(core, if s("path").is_empty() { "." } else { s("path") }.trim_start_matches("./"))?;
            let rows = list(&p)?;
            let text: Vec<String> = rows.iter().take(500).map(|r| format!("{}{}", r["name"].as_str().unwrap_or(""), if r["dir"] == true { "/".into() } else { format!("  {} B", r["size"]) })).collect();
            Ok(if text.is_empty() { "The folder is empty.".into() } else { text.join("\n") })
        }
        "file_read" => {
            let p = resolve(core, s("path"))?;
            let text = crate::rag::read_document(&p)?;
            let from = a["offset"].as_i64().unwrap_or(1).max(1) as usize;
            let part: Vec<&str> = text.lines().skip(from - 1).take(a["limit"].as_i64().unwrap_or(1500).max(1) as usize).collect();
            // Workspace files are mostly the assistant's own work; anything else may come from other people.
            let body = part.join("\n");
            Ok(if p.starts_with(&core.workspace) && !p.starts_with(core.workspace.join("attachments")) { body } else { untrusted(&p.to_string_lossy(), &body) })
        }
        "file_write" => {
            let p = resolve(core, s("path"))?;
            write(core, &p, s("content"))?;
            Ok(format!("Wrote {}.", p.display()))
        }
        "file_edit" => {
            let p = resolve(core, s("path"))?;
            write(core, &p, &edited(&std::fs::read_to_string(&p)?, s("old"), s("new"))?)?;
            Ok(format!("Edited {}.", p.display()))
        }
        "file_move" => {
            let (from, to) = (resolve(core, s("from"))?, resolve(core, s("to"))?);
            if to.exists() {
                bail!("{} already exists", to.display());
            }
            std::fs::create_dir_all(to.parent().context("invalid path")?)?;
            std::fs::rename(&from, &to)?;
            core.changed("files");
            Ok(format!("Moved to {}.", to.display()))
        }
        "file_delete" => {
            let p = resolve(core, s("path"))?;
            if p == core.workspace {
                bail!("the workspace itself cannot be deleted");
            }
            let to = stash(core, &p, false)?;
            core.changed("files");
            Ok(format!("Moved to the trash: {}", to.display()))
        }
        "file_search" => {
            let root = resolve(core, s("path"))?;
            let (q, mut out, mut stack, mut seen) = (s("query").to_lowercase(), Vec::new(), vec![root], 0);
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let (p, n) = (e.path(), e.file_name().to_string_lossy().to_lowercase());
                    seen += 1;
                    if seen > 50_000 || out.len() >= 100 || p.is_symlink() || matches!(n.as_str(), "node_modules" | "target" | ".git") {
                        continue;
                    }
                    if p.is_dir() {
                        stack.push(p.clone());
                    }
                    if n.contains(&q) {
                        out.push(p.display().to_string());
                    } else if p.is_file() && e.metadata().is_ok_and(|m| m.len() < 1_000_000) {
                        if let Ok(t) = std::fs::read_to_string(&p) {
                            if let Some((i, l)) = t.lines().enumerate().find(|(_, l)| l.to_lowercase().contains(&q)) {
                                out.push(format!("{}:{}: {}", p.display(), i + 1, clip(l.trim(), 160)));
                            }
                        }
                    }
                }
            }
            Ok(if out.is_empty() { "Nothing found.".into() } else { untrusted("file search", &out.join("\n")) })
        }
        _ => bail!("unknown file tool"),
    }
}

pub async fn shell(core: &Core, a: &Value) -> Result<String> {
    let command = a["command"].as_str().unwrap_or("").to_string();
    let mut argv = if cfg!(windows) { vec!["powershell".to_string(), "-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), command] } else { vec!["bash".to_string(), "-c".into(), command] };
    let network = a["network"] == true;
    let c = if a["unsandboxed"] == true || !sandbox::available() {
        let mut c = tokio::process::Command::new(&argv[0]);
        c.args(&argv[1..]).current_dir(&core.workspace);
        c
    } else {
        let blood = crate::apps::bin(core, "blood").and_then(|b| Some(b.parent()?.to_path_buf()));
        if let Some(b) = &blood {
            argv[2] = format!("PATH={}:$PATH\n{}", b.display(), argv[2]);
        }
        sandbox::wrap(&argv, &core.workspace, &[&core.workspace], &blood.iter().map(PathBuf::as_path).collect::<Vec<_>>(), network)?
    };
    let o = sandbox::run(c, None, Duration::from_secs(a["timeout"].as_u64().unwrap_or(120).clamp(1, 600))).await?;
    core.changed("files");
    let text = if network { untrusted("command with network access", &o.text) } else { o.text };
    Ok(format!("exit code {}\n{text}", o.code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;
    use serde_json::json;

    #[test]
    fn confinement() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        assert!(resolve(&core, "notes/new/file.txt").is_ok());
        for p in ["../x", "a/../../x", "/etc/passwd", "~/.ssh/id", ".ssh/key"] {
            assert!(resolve(&core, p).is_err(), "{p}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", core.workspace.join("link")).unwrap();
            assert!(resolve(&core, "link/passwd").is_err(), "symlinks are followed before the check");
            std::os::unix::fs::symlink("/nonexistent/x", core.workspace.join("dangling")).unwrap();
            assert!(resolve(&core, "dangling").is_err());
        }
    }

    #[test]
    fn write_edit_delete_keep_old_versions() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        tool(&core, "file_write", &json!({ "path": "a.txt", "content": "one two" })).unwrap();
        tool(&core, "file_edit", &json!({ "path": "a.txt", "old": "two", "new": "2" })).unwrap();
        assert_eq!(tool(&core, "file_read", &json!({ "path": "a.txt" })).unwrap(), "one 2");
        assert!(tool(&core, "file_delete", &json!({ "path": "." })).is_err());
        tool(&core, "file_delete", &json!({ "path": "a.txt" })).unwrap();
        let kept: Vec<String> = std::fs::read_dir(core.data.join("trash")).unwrap().map(|e| std::fs::read_to_string(e.unwrap().path().join("a.txt")).unwrap()).collect();
        assert_eq!(kept.len(), 2);
        assert!(edited("aa", "a", "b").is_err() && edited("a", "", "b").is_err());
    }
}
