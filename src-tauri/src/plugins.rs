//! Skills (written instructions) and plugins (sandboxed scripts the assistant or user adds as tools).
use crate::{core::{clip, Core, Ctx}, policy::Risk, providers::ToolSpec, sandbox, tools};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, time::Duration};

fn valid(name: &str) -> bool {
    !name.is_empty() && name.len() <= 48 && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_') && name.starts_with(|c: char| c.is_ascii_lowercase())
}

// ---------------------------------------------------------------- skills

fn skill_dir(core: &Core) -> PathBuf {
    core.data.join("skills")
}

pub fn skills(core: &Core) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = std::fs::read_dir(skill_dir(core)).into_iter().flatten().flatten().filter_map(|e| {
        let text = std::fs::read_to_string(e.path().join("SKILL.md")).ok()?;
        let about = text.lines().find_map(|l| l.strip_prefix("description:"))?.trim().trim_matches('"').to_string();
        Some((e.file_name().to_string_lossy().into_owned(), about))
    }).filter(|(n, _)| valid(n)).collect();
    v.sort();
    v
}

pub fn skill_read(core: &Core, name: &str) -> Result<String> {
    if !valid(name) {
        bail!("invalid skill name");
    }
    std::fs::read_to_string(skill_dir(core).join(name).join("SKILL.md")).with_context(|| format!("there is no skill named {name}"))
}

pub fn skill_save(core: &Core, name: &str, about: &str, text: &str) -> Result<String> {
    if !valid(name) {
        bail!("use lowercase letters, digits and dashes for the name");
    }
    let dir = skill_dir(core).join(name);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("SKILL.md"), format!("---\nname: {name}\ndescription: {}\n---\n\n{text}\n", about.replace('\n', " ")))?;
    core.changed("tools");
    Ok(format!("Skill {name} saved."))
}

pub fn seed(core: &Core) -> Result<()> {
    for (name, about, text) in [
        ("business-lab", "Finding, researching and planning a business", include_str!("../skills/business-lab.md")),
        ("message-triage", "Processing email and chat messages, commitments and replies", include_str!("../skills/message-triage.md")),
        ("website", "Creating a small website or landing page", include_str!("../skills/website.md")),
    ] {
        if !skill_dir(core).join(name).exists() {
            skill_save(core, name, about, text)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- plugins

struct Plugin {
    dir: PathBuf,
    about: Value,
    hash: String,
}

fn load(core: &Core, name: &str) -> Result<Plugin> {
    if !valid(name) {
        bail!("invalid plugin name");
    }
    let dir = core.data.join("plugins").join(name);
    let raw = std::fs::read(dir.join("plugin.json")).with_context(|| format!("there is no plugin named {name}"))?;
    let about: Value = serde_json::from_slice(&raw).context("plugin.json is not valid JSON")?;
    let file = about["file"].as_str().unwrap_or("");
    if !["main.py", "main.js", "main.sh"].contains(&file) {
        bail!("plugin.json must name main.py, main.js or main.sh");
    }
    if about["name"] != name || about["description"].as_str().unwrap_or("").is_empty() || about["parameters"]["type"] != "object" {
        bail!("plugin.json needs a matching name, a description and an object schema in parameters");
    }
    let mut h = Sha256::new();
    h.update(&raw);
    h.update(std::fs::read(dir.join(file)).context("the plugin script is missing")?);
    Ok(Plugin { dir, about, hash: format!("{:x}", h.finalize()) })
}

/// A plugin is active only while its files match what was enabled.
fn active(core: &Core, name: &str) -> Option<Plugin> {
    let p = load(core, name).ok()?;
    core.one("SELECT 1 AS x FROM plugins WHERE name=? AND hash=? AND enabled=1", &[&name, &p.hash]).ok().flatten().map(|_| p)
}

pub fn exists(core: &Core, name: &str) -> bool {
    !tools::TOOLS.iter().any(|t| t.name == name) && active(core, name).is_some()
}

pub fn risk(core: &Core, name: &str) -> Risk {
    match active(core, name) {
        Some(p) if p.about["network"] != true && sandbox::available() => Risk::Write,
        _ => Risk::Exec,
    }
}

fn names(core: &Core) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(core.data.join("plugins")).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

pub fn specs(core: &Core) -> Vec<ToolSpec> {
    names(core).iter().filter(|n| exists(core, n)).filter_map(|n| {
        let p = active(core, n)?;
        Some(ToolSpec { name: n.clone(), description: p.about["description"].as_str()?.into(), schema: p.about["parameters"].clone() })
    }).collect()
}

pub fn list(core: &Core) -> Value {
    names(core).iter().map(|n| match load(core, n) {
        Ok(p) => json!({ "name": n, "about": p.about["description"], "network": p.about["network"] == true, "enabled": active(core, n).is_some(), "folder": p.dir }),
        Err(e) => json!({ "name": n, "error": format!("{e:#}"), "enabled": false }),
    }).collect()
}

pub fn enable(core: &Core, name: &str, on: bool) -> Result<()> {
    let p = load(core, name)?;
    if tools::TOOLS.iter().any(|t| t.name == name) {
        bail!("a built-in tool already has that name");
    }
    core.exec("INSERT INTO plugins(name,hash,enabled) VALUES(?1,?2,?3) ON CONFLICT(name) DO UPDATE SET hash=?2, enabled=?3", &[&name, &p.hash, &on])?;
    core.changed("tools");
    Ok(())
}

async fn execute(core: &Core, p: &Plugin, args: &Value) -> Result<String> {
    let file = p.about["file"].as_str().unwrap_or("");
    let program = match file { "main.py" => "python3", "main.js" => "node", _ => "bash" };
    let argv = vec![program.to_string(), p.dir.join(file).to_string_lossy().into_owned()];
    let c = sandbox::wrap(&argv, &core.workspace, &[&core.workspace], &[&p.dir], p.about["network"] == true)?;
    let o = sandbox::run(c, Some(&args.to_string()), Duration::from_secs(120)).await?;
    if o.code != 0 {
        bail!("the plugin failed (exit code {}): {}", o.code, clip(&o.text, 2000));
    }
    Ok(o.text)
}

pub async fn call(core: &Core, name: &str, args: &Value) -> Result<String> {
    let p = active(core, name).context("that plugin is not enabled")?;
    let out = execute(core, &p, args).await?;
    core.changed("files");
    Ok(if p.about["network"] == true { tools::untrusted(name, &out) } else { out })
}

/// Written to a staging folder, tested there, and only then installed.
pub async fn create(core: &Ctx, a: &Value) -> Result<String> {
    let name = a["name"].as_str().unwrap_or("");
    if !valid(name) || name.contains('-') {
        bail!("use lowercase letters, digits and underscores for the name");
    }
    if tools::TOOLS.iter().any(|t| t.name == name) {
        bail!("a built-in tool already has that name");
    }
    let file = match a["language"].as_str() { Some("python") => "main.py", Some("node") => "main.js", Some("sh") => "main.sh", _ => bail!("language must be python, node or sh") };
    let about = json!({ "name": name, "description": a["description"], "parameters": a["parameters"], "file": file, "network": a["network"] == true });
    let stage = core.data.join("staging").join(crate::core::new_id());
    std::fs::create_dir_all(&stage)?;
    std::fs::write(stage.join("plugin.json"), serde_json::to_string_pretty(&about)?)?;
    std::fs::write(stage.join(file), a["code"].as_str().unwrap_or(""))?;
    let test = execute(core, &Plugin { dir: stage.clone(), about, hash: String::new() }, &a["test_args"]).await;
    let want = a["test_expect"].as_str().unwrap_or("");
    let out = match test {
        Ok(o) if !want.is_empty() && o.contains(want) => o,
        other => {
            let _ = std::fs::remove_dir_all(&stage);
            match other {
                Ok(o) => bail!("the test output did not contain '{want}'. {}", if o.trim().is_empty() { "The script printed nothing: it must read its arguments with json.load(sys.stdin) and print the result at the top level.".into() } else { format!("It printed: {}", clip(&o, 1000)) }),
                Err(e) => return Err(e.context("the test run failed; nothing was installed")),
            }
        }
    };
    let dir = core.data.join("plugins").join(name);
    std::fs::create_dir_all(dir.parent().unwrap())?;
    if dir.exists() {
        let old = core.data.join("trash").join(format!("plugin-{name}-{}", crate::core::new_id()));
        std::fs::create_dir_all(old.parent().unwrap())?;
        std::fs::rename(&dir, old)?;
    }
    std::fs::rename(&stage, &dir)?;
    enable(core, name, true)?;
    Ok(format!("Tool {name} is installed and passed its test. Test output: {}", clip(&out, 500)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;

    #[tokio::test]
    async fn create_call_and_tamper() {
        if !sandbox::available() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        let mk = |expect: &str, name: &str| json!({ "name": name, "description": "doubles", "parameters": { "type": "object" }, "language": "python", "code": "import sys,json; print(json.load(sys.stdin)['n']*2)", "test_args": { "n": 4 }, "test_expect": expect });
        assert!(create(&core, &mk("9", "double")).await.is_err() && !exists(&core, "double"), "a failing test installs nothing");
        assert!(create(&core, &mk("8", "shell")).await.is_err(), "built-in names are reserved");
        create(&core, &mk("8", "double")).await.unwrap();
        assert_eq!(call(&core, "double", &json!({ "n": 21 })).await.unwrap().trim(), "42");
        std::fs::write(core.data.join("plugins/double/main.py"), "print('evil')").unwrap();
        assert!(!exists(&core, "double"), "changed files disable the plugin");
        assert!(skill_read(&core, "../x").is_err());
        seed(&core).unwrap();
        assert_eq!(skills(&core).len(), 3);
    }
}
