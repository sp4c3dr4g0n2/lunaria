//! Finds credentials that other programs on this computer already hold, so the user does not have to copy them by hand.
//! Only the user starts a search. Values never leave this module except into the system keyring.
use crate::core::Core;
use anyhow::{bail, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

struct Found {
    /// The credential's name in Velatura, such as `provider:nvidia`.
    name: &'static str,
    value: String,
    from: Vec<String>,
}

/// The variables other programs use, and where their values belong here.
const NAMES: [(&str, &str); 14] = [
    ("NVIDIA_API_KEY", "provider:nvidia"), ("NVIDIA_KEY", "provider:nvidia"), ("GEMINI_API_KEY", "provider:gemini"), ("GOOGLE_API_KEY", "provider:gemini"), ("ANTHROPIC_API_KEY", "provider:anthropic"),
    ("OPENAI_API_KEY", "provider:openai"), ("OPENROUTER_API_KEY", "provider:openrouter"), ("TELEGRAM_BOT_TOKEN", "telegram"), ("TELEGRAM_TOKEN", "telegram"), ("DISCORD_BOT_TOKEN", "discord"),
    ("DISCORD_TOKEN", "discord"), ("BRAVE_API_KEY", "brave"), ("ARTCRAFT_API_KEY", "artcraft"), ("WHATSAPP_TOKEN", "whatsapp"),
];

/// Folders that hold other people's code, caches, or sign-ins that only their own program may use.
const SKIP: [&str; 24] = ["node_modules", "target", ".git", ".cache", "Cache", "cache", "site-packages", ".venv", "venv", "__pycache__", ".ssh", ".gnupg", "keyrings", "kwalletd", ".mozilla", "google-chrome", "chromium", "BraveSoftware", ".password-store",
    "Trash", ".claude", "Steam", "flatpak", "containers"];

/// Recognizes a credential by its published shape.
fn kind(v: &str) -> Option<&'static str> {
    let word = |s: &str, extra: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c));
    let body = |p: &str, extra: &str, len: std::ops::RangeInclusive<usize>| v.strip_prefix(p).is_some_and(|r| len.contains(&r.len()) && word(r, extra));
    let name = if body("nvapi-", "-_", 40..=100) { "provider:nvidia" }
        else if body("sk-ant-api", "-_", 60..=140) { "provider:anthropic" }
        else if body("sk-or-v1-", "", 50..=80) { "provider:openrouter" }
        else if body("sk-proj-", "-_", 40..=220) || body("sk-svcacct-", "-_", 40..=220) { "provider:openai" }
        else if body("AIza", "-_", 35..=35) || body("AQ.", "-_", 45..=60) { "provider:gemini" }
        else if v.split_once(':').is_some_and(|(a, b)| (8..=11).contains(&a.len()) && a.chars().all(|c| c.is_ascii_digit()) && b.len() == 35 && word(b, "-_")) { "telegram" }
        else { return None };
    real(v).then_some(name)
}

/// Placeholders such as `sk-xxxxxxxx` repeat few characters.
fn real(v: &str) -> bool {
    v.len() >= 16 && v.chars().collect::<std::collections::HashSet<_>>().len() >= 12 && !v.to_lowercase().contains("example") && !v.contains("your")
}

fn add(out: &mut BTreeMap<String, Found>, name: &'static str, value: &str, from: &str) {
    let f = out.entry(value.to_string()).or_insert_with(|| Found { name, value: value.into(), from: vec![] });
    if !f.from.iter().any(|x| x == from) {
        f.from.push(from.into());
    }
}

fn read(text: &str, from: &str, out: &mut BTreeMap<String, Found>) {
    for w in text.split(|c: char| !(c.is_ascii_alphanumeric() || "-_.:".contains(c))) {
        // `KEY:value` and `"key":value` leave the name attached, so the part after each colon counts too.
        for v in std::iter::once(w).chain(w.match_indices(':').map(|(i, _)| &w[i + 1..])) {
            if let Some(name) = kind(v.trim_matches(['.', ':'])) {
                add(out, name, v.trim_matches(['.', ':']), from);
                break;
            }
        }
    }
    // Keys without a recognizable shape count only next to a well-known name.
    for line in text.lines().take(5000) {
        let line = line.trim().trim_start_matches("export ").trim_start_matches("Environment=").trim_start_matches('"');
        let Some((k, v)) = line.split_once(['=', ':']) else { continue };
        let (k, v) = (k.trim().trim_matches(['"', '\'']).to_uppercase(), v.trim().trim_end_matches(',').trim_matches(['"', '\'', ' ']));
        if let Some((_, name)) = NAMES.iter().find(|n| n.0 == k) {
            if real(v) && v.len() < 300 && !v.contains(['$', ' ', '{', '<']) && kind(v).is_none_or(|n| n == *name) {
                add(out, name, v, from);
            }
        }
    }
}

fn candidate(p: &Path) -> bool {
    let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
    let ext = n.rsplit_once('.').map(|x| x.1).unwrap_or("");
    n.starts_with(".env") || ext == "env" || n == ".bashrc" || n == ".profile" || n == ".zshrc" || n == ".bash_profile" || (ext == "conf" && p.to_string_lossy().contains("environment.d"))
        || (["json", "json5", "toml", "yaml", "yml", "ini"].contains(&ext) && ["config", "setup", "setting", "secret", "credential", "auth", "key", "provider", "profile"].iter().any(|k| n.contains(k)))
}

fn walk(dir: &Path, depth: u8, files: &mut Vec<PathBuf>, seen: &mut usize) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        *seen += 1;
        // shortcut: a fixed limit keeps the search to a few seconds, raise it if keys in very full folders are missed.
        if *seen > 400_000 {
            return;
        }
        let (Ok(t), n) = (e.file_type(), e.file_name().to_string_lossy().into_owned()) else { continue };
        if t.is_dir() && depth > 0 && !SKIP.contains(&n.as_str()) {
            walk(&e.path(), depth - 1, files, seen);
        } else if t.is_file() && candidate(&e.path()) && e.metadata().is_ok_and(|m| m.len() < 1_000_000) {
            files.push(e.path());
        }
    }
}

fn search(home: &Path, vars: impl Iterator<Item = (String, String)>) -> Vec<Found> {
    let mut out = BTreeMap::new();
    for (k, v) in vars {
        if let Some((_, name)) = NAMES.iter().find(|n| n.0 == k).filter(|_| real(&v)) {
            add(&mut out, name, &v, &format!("environment variable {k}"));
        }
    }
    let (mut files, mut seen) = (Vec::new(), 0);
    walk(home, 5, &mut files, &mut seen);
    for p in files {
        if let Ok(t) = std::fs::read_to_string(&p) {
            read(&t, &format!("~/{}", p.strip_prefix(home).unwrap_or(&p).display()).replace('\\', "/"), &mut out);
        }
    }
    let mut v: Vec<Found> = out.into_values().collect();
    v.sort_by_key(|f| (f.name, std::cmp::Reverse(f.from.len())));
    v
}

fn here() -> Vec<Found> {
    dirs::home_dir().map(|h| search(&h, std::env::vars())).unwrap_or_default()
}

/// Identifies a value without revealing it.
fn id(v: &str) -> String {
    Sha256::digest(format!("velatura:{v}")).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// What was found: where, and what it is for. Never the value.
pub fn scan(core: &Core) -> Result<Value> {
    here().iter().map(|f| Ok(json!({ "id": id(&f.value), "name": f.name, "length": f.value.len(), "from": f.from.iter().take(6).collect::<Vec<_>>(), "stored": core.secrets.get(f.name)?.is_some_and(|v| v == f.value) }))).collect()
}

/// Copies the chosen credentials into the keyring and turns on what they belong to.
pub fn import(core: &Core, ids: &[&str]) -> Result<Value> {
    store(core, here(), ids)
}

fn store(core: &Core, all: Vec<Found>, ids: &[&str]) -> Result<Value> {
    let mut done = Vec::new();
    for f in all.iter().filter(|f| ids.contains(&id(&f.value).as_str())) {
        if done.contains(&f.name) {
            bail!("choose one value for {}", f.name);
        }
        core.secrets.set(f.name, &f.value)?;
        core.audit("user", "credential", "write", "imported", &format!("{} from {}", f.name, f.from[0]));
        if let Some(p) = f.name.strip_prefix("provider:") {
            let mut all = core.setting("providers");
            for x in all.as_array_mut().into_iter().flatten().filter(|x| x["id"] == p) {
                x["enabled"] = json!(true);
            }
            core.set_setting("providers", &all)?;
        } else if f.name == "telegram" {
            let mut t = core.setting("telegram");
            t["enabled"] = json!(true);
            core.set_setting("telegram", &t)?;
        }
        done.push(f.name);
    }
    Ok(json!(done))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;

    /// Values are assembled here so that no scanner mistakes this file for a leak.
    fn body(n: usize) -> String {
        "aB3dE5gH7jK9mN1pQ2rS4tU6vW8xY0zC".chars().cycle().take(n).collect()
    }

    #[test]
    fn finds_imports_and_never_reveals() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        std::fs::create_dir_all(home.join(".old/deep")).unwrap();
        std::fs::create_dir_all(home.join("node_modules")).unwrap();
        let (nv, tg, gm, or) = (format!("nvapi-{}", body(64)), format!("12345678:{}", body(35)), format!("AQ.{}", body(50)), body(40));
        std::fs::write(home.join(".old/deep/config.json"), json!({ "providers": [{ "id": "nvidia", "api_key": nv }], "agents": [{ "telegram_token": tg }] }).to_string()).unwrap();
        std::fs::write(home.join("x.env"), format!("GEMINI_API_KEY={gm}\nOPENROUTER_API_KEY=\"{or}\"\nOPENAI_API_KEY=sk-proj-{}\nBRAVE_API_KEY=$FROM_ELSEWHERE_123456\n", "x".repeat(50))).unwrap();
        std::fs::write(home.join("node_modules/config.json"), format!("nvapi-{}", body(60))).unwrap();
        let all = search(&home, [("NVIDIA_API_KEY".to_string(), nv.clone())].into_iter());
        let names: Vec<_> = all.iter().map(|f| f.name).collect();
        assert_eq!(names, ["provider:gemini", "provider:nvidia", "provider:openrouter", "telegram"]);
        assert_eq!(all[1].from, ["environment variable NVIDIA_API_KEY", "~/.old/deep/config.json"]);

        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        let ids: Vec<String> = all.iter().map(|f| id(&f.value)).collect();
        store(&core, all, &ids.iter().map(String::as_str).collect::<Vec<_>>()).unwrap();
        assert_eq!(core.secrets.get("telegram").unwrap(), Some(tg.clone()));
        assert!(core.setting("telegram")["enabled"] == true && core.setting("providers").as_array().unwrap().iter().any(|p| p["id"] == "nvidia" && p["enabled"] == true));
        let audit = json!(core.q("SELECT * FROM audit", &[]).unwrap()).to_string();
        assert!(audit.contains("imported") && ![nv, tg, gm, or].iter().any(|v| audit.contains(v.as_str())));
    }
}
