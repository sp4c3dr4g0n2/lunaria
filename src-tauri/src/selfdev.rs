//! Self-development: edits happen in a separate Git worktree and reach the source only after every check passes.
use crate::{core::{clip, Core, Ctx}, files, policy::Risk, sandbox};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, time::Duration};

/// Files that hold the safety rules. A merge that touches them always needs the user's approval.
const GUARDED: [&str; 10] = ["policy.rs", "sandbox.rs", "selfdev.rs", "secrets.rs", "agent.rs", "tools.rs", "api.rs", "files.rs", "plugins.rs", "scripts/"];

fn source(core: &Core) -> Result<PathBuf> {
    let s = core.setting("source_dir");
    let p = PathBuf::from(s.as_str().filter(|p| !p.is_empty()).context("set the source folder in Settings > Advanced first")?).canonicalize().context("the source folder does not exist")?;
    if !p.join("src-tauri/tauri.conf.json").exists() || !p.join(".git").exists() {
        bail!("{} is not Velatura's Git source folder", p.display());
    }
    Ok(p)
}

fn tree(core: &Core) -> PathBuf {
    core.data.join("selfdev").join("work")
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    // Hooks are disabled so that merged files cannot run code through Git.
    let o = std::process::Command::new("git").args(["-c", "core.hooksPath=/dev/null", "-c", "user.name=Velatura", "-c", "user.email=velatura@localhost"]).args(args).current_dir(dir).output().context("Git is not installed")?;
    if !o.status.success() {
        bail!("git {}: {}", args[0], String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim_end().to_string())
}

/// The user may let the assistant change every file, including the ones that hold its rules, once the checks pass.
pub fn full(core: &Core) -> bool {
    core.setting("self_access") == "full"
}

pub fn merge_risk(core: &Core) -> Risk {
    if full(core) {
        return Risk::Exec;
    }
    let changed = source(core).and_then(|s| { let base = git(&s, &["rev-parse", "HEAD"])?; git(&tree(core), &["add", "-A"])?; git(&tree(core), &["diff", "--cached", "--name-only", &base]) });
    match changed {
        Ok(c) if !c.lines().any(|l| GUARDED.iter().any(|g| l.ends_with(g) || l.starts_with(g))) => Risk::Exec,
        _ => Risk::Destructive,
    }
}

async fn checks(core: &Core, src: &Path, work: &Path, install: bool) -> Result<String> {
    if !cfg!(unix) {
        bail!("changing the source is available on Linux only, because the checks need its sandbox");
    }
    let home = dirs::home_dir().context("no home folder")?;
    let target = core.data.join("selfdev").join("target");
    std::fs::create_dir_all(&target)?;
    let (cargo, rustup, modules) = (home.join(".cargo"), home.join(".rustup"), src.join("node_modules"));
    let link = work.join("node_modules");
    #[cfg(unix)]
    if link.symlink_metadata().is_err() {
        std::os::unix::fs::symlink(&modules, &link)?;
    }
    // The speech library's build script downloads this unless it is told where the copy from the last build is.
    let speech = std::fs::read_dir(src.join("src-tauri/target/sherpa-onnx-prebuilt")).into_iter().flatten().flatten().map(|e| e.path().join("lib")).find(|p| p.is_dir());
    let env = format!("export {}HOME={h} CARGO_HOME={h}/.cargo RUSTUP_HOME={h}/.rustup CARGO_TARGET_DIR={t} VELATURA_NESTED=1 PATH={h}/.cargo/bin:$PATH", speech.as_ref().map(|p| format!("SHERPA_ONNX_LIB_DIR={} ", p.display())).unwrap_or_default(), h = home.display(), t = target.display());
    let mut out = String::new();
    // The registry only: credentials.toml in ~/.cargo stays hidden.
    let ro: Vec<PathBuf> = [cargo.join("registry"), cargo.join("bin"), rustup, modules].into_iter().chain(speech).filter(|p| p.exists()).collect();
    // The runner loader keeps Vite from writing into the read-only node_modules.
    for (name, script) in if install { &[("program", "npx --no-install vite build --configLoader runner && cd src-tauri && cargo build --offline --release --features tauri/custom-protocol")][..] } else { &[("interface", "npx --no-install tsc --noEmit && npx --no-install vitest run --configLoader runner && npx --no-install vite build --configLoader runner"), ("core", "cd src-tauri && cargo test --offline --lib")][..] } {
        let argv = vec!["bash".into(), "-c".into(), format!("{env}; {script}")];
        let c = sandbox::wrap(&argv, work, &[work, &target], &ro.iter().map(PathBuf::as_path).collect::<Vec<_>>(), false)?;
        let o = sandbox::run(c, None, Duration::from_secs(1800)).await?;
        let tail: String = o.text.chars().rev().take(3000).collect::<Vec<_>>().into_iter().rev().collect();
        if o.code != 0 {
            bail!("the {name} checks failed:\n{tail}");
        }
        out.push_str(&format!("{name}: passed\n"));
    }
    Ok(out)
}

/// The per-user installation, which needs no administrator rights to change. The launcher sets this.
fn root() -> Option<PathBuf> {
    std::env::var_os("VELATURA_ROOT").map(PathBuf::from).filter(|p| p.join("current").exists())
}

/// True when a newer build waits for a restart.
pub fn pending() -> bool {
    let Some(r) = root() else { return false };
    let now = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    now.is_some() && r.join("current").canonicalize().ok() != now
}

/// Builds the source and makes it the version for the next start. The launcher goes back to the previous one if it fails to start.
async fn install(core: &Core, src: &Path) -> Result<String> {
    let root = root().context("only the per-user installation (scripts/install-user.sh) can replace itself")?;
    let work = core.data.join("selfdev").join("build");
    let _ = git(src, &["worktree", "remove", "--force", &work.to_string_lossy()]);
    git(src, &["worktree", "add", "--detach", &work.to_string_lossy(), "HEAD"])?;
    let done = checks(core, src, &work, true).await;
    let _ = git(src, &["worktree", "remove", "--force", &work.to_string_lossy()]);
    done?;
    switch(&root, &core.data.join("selfdev/target/release/velatura"))?;
    core.notify("Velatura improved itself", "The new version starts with the next restart.");
    core.changed("version");
    Ok("Built. It runs from the next start; if it cannot start, the previous version comes back.".into())
}

fn switch(root: &Path, program: &Path) -> Result<()> {
    let versions = root.join("versions");
    let to = versions.join(format!("{}-{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), crate::core::new_id()));
    std::fs::create_dir_all(&to)?;
    std::fs::copy(program, to.join("velatura")).context("the built program is missing")?;
    let old = root.join("current").canonicalize()?;
    #[cfg(unix)]
    for (name, target) in [("previous", &old), ("current", &to)] {
        let tmp = root.join(format!(".{name}"));
        let _ = std::fs::remove_file(&tmp);
        std::os::unix::fs::symlink(target, &tmp)?;
        std::fs::rename(&tmp, root.join(name))?;
    }
    for e in std::fs::read_dir(&versions)?.flatten().filter(|e| e.path() != to && e.path() != old) {
        let _ = std::fs::remove_dir_all(e.path());
    }
    Ok(())
}

pub async fn tool(core: &Ctx, a: &Value) -> Result<String> {
    let s = |k: &str| a[k].as_str().unwrap_or("");
    let (src, work) = (source(core)?, tree(core));
    let action = s("action");
    if !matches!(action, "start" | "rollback" | "install") && !work.exists() {
        bail!("nothing is in progress; use start first");
    }
    let path = || files::confine(&work.join(s("path")), &[work.canonicalize()?]).and_then(|p| if p.components().any(|c| c.as_os_str() == ".git") { bail!("the .git folder is off limits") } else { Ok(p) });
    match action {
        "start" => {
            if work.exists() {
                bail!("a change is already in progress; merge or discard it first");
            }
            std::fs::create_dir_all(work.parent().unwrap())?;
            let _ = git(&src, &["worktree", "prune"]);
            let branch = format!("velatura/self-{}-{}", chrono::Local::now().format("%Y%m%d"), crate::core::new_id());
            git(&src, &["worktree", "add", "-b", &branch, &work.to_string_lossy(), "HEAD"])?;
            Ok(format!("Working copy ready on branch {branch}. CLAUDE.md explains the project. Files:\n{}", git(&work, &["ls-files", "src", "src-tauri/src", "docs"])?))
        }
        "list" => Ok(git(&work, &["ls-files", "--cached", "--others", "--exclude-standard"])?.lines().filter(|l| l.starts_with(s("path")) && !l.starts_with(".claude/")).collect::<Vec<_>>().join("\n")),
        "read" => Ok(std::fs::read_to_string(path()?)?),
        "write" => {
            let p = path()?;
            std::fs::create_dir_all(p.parent().context("invalid path")?)?;
            std::fs::write(&p, s("content"))?;
            Ok("Written.".into())
        }
        "edit" => {
            let p = path()?;
            std::fs::write(&p, files::edited(&std::fs::read_to_string(&p)?, s("old"), s("new"))?)?;
            Ok("Edited.".into())
        }
        "diff" => {
            git(&work, &["add", "-A"])?;
            Ok(clip(&git(&work, &["diff", "--cached", "HEAD"])?, 20_000))
        }
        "test" => {
            let out = checks(core, &src, &work, false).await?;
            git(&work, &["add", "-A"])?;
            // The exact tested content is recorded; any later edit makes it stale.
            core.set_setting("_selfdev_tested", &json!(git(&work, &["write-tree"])?))?;
            Ok(format!("{out}Ready to merge."))
        }
        "merge" => {
            git(&work, &["add", "-A"])?;
            if core.setting("_selfdev_tested") != json!(git(&work, &["write-tree"])?) {
                bail!("run test first; the current content has not passed the checks");
            }
            if s("message").trim().is_empty() {
                bail!("describe the change in message");
            }
            if !git(&src, &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
                bail!("the source folder has uncommitted changes; the user should commit them first");
            }
            if git(&src, &["merge-base", "HEAD", &git(&work, &["rev-parse", "HEAD"])?])? != git(&src, &["rev-parse", "HEAD"])? {
                bail!("the source changed since this work started; discard and start again");
            }
            let before = git(&src, &["rev-parse", "HEAD"])?;
            git(&work, &["commit", "-m", s("message")])?;
            let after = git(&work, &["rev-parse", "HEAD"])?;
            git(&src, &["merge", "--ff-only", &after])?;
            core.set_setting("_selfdev_last", &json!({ "before": before, "after": after }))?;
            git(&src, &["worktree", "remove", "--force", &work.to_string_lossy()])?;
            Ok(format!("Merged as {}. Use install to build it; it then runs from the next start.", &after[..10]))
        }
        "discard" => {
            git(&src, &["worktree", "remove", "--force", &work.to_string_lossy()])?;
            Ok("Discarded. The source was not touched.".into())
        }
        "rollback" => {
            let last = core.setting("_selfdev_last");
            let after = last["after"].as_str().context("there is no merge to undo")?;
            if !git(&src, &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
                bail!("the source folder has uncommitted changes; the user should commit them first");
            }
            git(&src, &["revert", "--no-edit", after])?;
            core.set_setting("_selfdev_last", &Value::Null)?;
            Ok(format!("Undone with a new commit; {} stays in the history.", &after[..10]))
        }
        "install" => install(core, &src).await,
        x => bail!("unknown action {x}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;

    #[cfg(unix)]
    #[tokio::test]
    async fn worktree_merge_and_rollback() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        let src = d.path().join("src");
        std::fs::create_dir_all(src.join("src-tauri/src")).unwrap();
        std::fs::write(src.join("src-tauri/tauri.conf.json"), "{}").unwrap();
        std::fs::write(src.join("a.txt"), "one").unwrap();
        git(&src, &["init", "-q", "-b", "main"]).unwrap();
        git(&src, &["add", "-A"]).unwrap();
        git(&src, &["commit", "-qm", "x"]).unwrap();
        core.set_setting("source_dir", &json!(src)).unwrap();
        let run = |v: Value| { let c = core.clone(); async move { tool(&c, &v).await } };
        run(json!({ "action": "start" })).await.unwrap();
        assert!(run(json!({ "action": "read", "path": "../../velatura.db" })).await.is_err());
        assert!(run(json!({ "action": "write", "path": ".git", "content": "x" })).await.is_err());
        run(json!({ "action": "edit", "path": "a.txt", "old": "one", "new": "two" })).await.unwrap();
        assert_eq!(merge_risk(&core), Risk::Exec);
        assert!(run(json!({ "action": "merge", "message": "m" })).await.is_err(), "untested work cannot merge");
        core.set_setting("_selfdev_tested", &json!(git(&tree(&core), &["write-tree"]).unwrap())).unwrap();
        run(json!({ "action": "merge", "message": "m" })).await.unwrap();
        assert_eq!(std::fs::read_to_string(src.join("a.txt")).unwrap(), "two");
        run(json!({ "action": "rollback" })).await.unwrap();
        assert_eq!(std::fs::read_to_string(src.join("a.txt")).unwrap(), "one");
        run(json!({ "action": "start" })).await.unwrap();
        run(json!({ "action": "write", "path": "src-tauri/src/policy.rs", "content": "x" })).await.unwrap();
        assert_eq!(merge_risk(&core), Risk::Destructive, "safety files need approval");
        core.set_setting("self_access", &json!("full")).unwrap();
        assert_eq!(merge_risk(&core), Risk::Exec, "unless the user gave full access");
    }

    #[cfg(unix)]
    #[test]
    fn switching_keeps_the_previous_version() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("versions/a")).unwrap();
        std::os::unix::fs::symlink(root.join("versions/a"), root.join("current")).unwrap();
        std::fs::write(root.join("new"), "2").unwrap();
        switch(&root, &root.join("new")).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("current/velatura")).unwrap(), "2");
        assert_eq!(root.join("previous").canonicalize().unwrap(), root.join("versions/a"));
        switch(&root, &root.join("new")).unwrap();
        assert!(!root.join("versions/a").exists() && std::fs::read_dir(root.join("versions")).unwrap().count() == 2);
    }

    /// The whole cycle with the real checks. Give a clone with node_modules in VELATURA_CLONE; takes minutes.
    #[tokio::test]
    #[cfg(unix)]
    #[ignore]
    async fn real_checks_on_a_clone() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        core.set_setting("source_dir", &json!(std::env::var("VELATURA_CLONE").unwrap())).unwrap();
        let run = |v: Value| { let c = core.clone(); async move { tool(&c, &v).await } };
        run(json!({ "action": "start" })).await.unwrap();
        run(json!({ "action": "edit", "path": "src/util.ts", "old": "export", "new": "exprt" })).await.unwrap_err();
        run(json!({ "action": "write", "path": "src/broken.ts", "content": "const x: number = 'a';\nexport default x;" })).await.unwrap();
        assert!(run(json!({ "action": "test" })).await.unwrap_err().to_string().contains("interface checks failed"));
        run(json!({ "action": "write", "path": "src/broken.ts", "content": "export default 1;\n" })).await.unwrap();
        println!("{}", run(json!({ "action": "test" })).await.unwrap());
        let diff = run(json!({ "action": "diff" })).await.unwrap();
        assert!(diff.contains("broken.ts") && !diff.contains("node_modules"), "{diff}");
        println!("{}", run(json!({ "action": "merge", "message": "test change" })).await.unwrap());
        run(json!({ "action": "rollback" })).await.unwrap();
    }
}
