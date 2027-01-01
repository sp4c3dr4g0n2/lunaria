//! The user's own Firefox, operated through agent-browser. Lunaria starts it so that it can be controlled, and works in
//! its own tabs. Looking is free; anything that acts on a page follows the autonomy level, because a click can send or buy.
use crate::{core::{clip, Core}, tools::which};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{path::PathBuf, process::Stdio, sync::Mutex, time::Duration};
use tokio::net::TcpStream;

const PREFIX: &str = "mcp__browser__agent_browser_";
const LOOK: [&str; 11] = ["tab_new", "read", "snapshot", "screenshot", "scroll", "back", "wait_for_text", "tab_list", "tab_switch", "tab_close", "dialog_dismiss"];
const ACT: [&str; 8] = ["click", "fill", "type", "press", "select", "check", "uncheck", "dialog_accept"];
/// Everything else, such as extra program arguments or file paths, would let a page's text reach beyond the browser.
const ARGS: [&str; 12] = ["url", "selector", "text", "key", "values", "direction", "amount", "interactive", "fullPage", "tab", "clear", "waitTimeoutMs"];

/// Address and outline of the page last looked at, so that an approval can name the button instead of "@e5".
static SEEN: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));

pub fn is(tool: &str) -> bool {
    tool.starts_with(PREFIX)
}

fn allowed(short: &str, arg: &str) -> bool {
    // read with an address fetches outside the browser.
    ARGS.contains(&arg) && !(short == "read" && arg == "url")
}

/// Keeps only the tools and arguments the assistant may use, and marks which ones merely look.
pub fn trim(tools: &mut Vec<Value>) {
    tools.retain_mut(|t| {
        let short = t["name"].as_str().unwrap_or("").trim_start_matches("agent_browser_").to_string();
        t["annotations"] = json!({ "readOnlyHint": LOOK.contains(&short.as_str()) });
        if let Some(p) = t["inputSchema"]["properties"].as_object_mut() {
            p.retain(|k, _| allowed(&short, k));
        }
        LOOK.contains(&short.as_str()) || ACT.contains(&short.as_str())
    });
}

/// Where a Firefox that can be controlled announces itself: a file in its profile.
async fn running() -> Option<u64> {
    let home = dirs::home_dir()?;
    let mut profiles: Vec<PathBuf> = match std::env::var_os("LUNARIA_FIREFOX_PROFILE") {
        Some(p) => vec![p.into()],
        None => [home.join("snap/firefox/common/.mozilla/firefox"), home.join(".mozilla/firefox"), dirs::config_dir()?.join("mozilla/firefox"), dirs::config_dir()?.join("Mozilla/Firefox/Profiles")]
            .iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path()).collect(),
    };
    profiles.retain(|p| p.join("WebDriverBiDiServer.json").is_file());
    for p in profiles {
        let port = std::fs::read(p.join("WebDriverBiDiServer.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["ws_port"].as_u64());
        // The file stays behind after a crash.
        if let Some(port) = port.filter(|p| *p <= 65_535) {
            if TcpStream::connect(("127.0.0.1", port as u16)).await.is_ok() {
                return Some(port);
            }
        }
    }
    None
}

/// Opens Firefox if needed and points agent-browser at it.
async fn ready(core: &Core) -> Result<u64> {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    let mut port = running().await;
    if port.is_none() {
        let bin = which("firefox").or_else(|| Some(PathBuf::from("C:/Program Files/Mozilla Firefox/firefox.exe")).filter(|p| p.is_file())).context("Firefox is not installed")?;
        let mut c = std::process::Command::new(bin);
        // Port 0 lets Firefox choose a free one. It accepts programs on this computer only.
        c.arg("--remote-debugging-port=0").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Some(p) = std::env::var_os("LUNARIA_FIREFOX_PROFILE") {
            c.args(["--no-remote", "--profile"]).arg(p);
        }
        let mut child = c.spawn().context("could not start Firefox")?;
        std::thread::spawn(move || child.wait());
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            port = running().await;
            if port.is_some() {
                break;
            }
        }
    }
    let port = port.context("Firefox is already open in a way that cannot be controlled. Ask the user to close it completely once; then try again and Lunaria opens it itself, with the same profile")?;
    let want = json!({ "cdp": format!("ws://127.0.0.1:{port}/session") }).to_string();
    let file = home(core).join("config.json");
    if std::fs::read_to_string(&file).ok().as_deref() != Some(&want) {
        std::fs::create_dir_all(home(core))?;
        std::fs::write(&file, want)?;
    }
    Ok(port)
}

fn home(core: &Core) -> PathBuf {
    crate::apps::dir(core, "browser").join("home")
}

pub async fn connect(core: &Core, bin: PathBuf) -> Result<()> {
    ready(core).await?;
    let home = home(core);
    core.mcp.connect(core, &json!({ "name": "browser", "command": bin, "args": ["mcp", "--config", home.join("config.json")], "trusted": true, "browser": true,
        "vars": { "HOME": home, "USERPROFILE": home, "AGENT_BROWSER_MAX_OUTPUT": "20000", "AGENT_BROWSER_IDLE_TIMEOUT_MS": "600000" } })).await?;
    Ok(())
}

/// Repairs and checks the arguments. Runs before the approval, so that nobody is asked about a call that cannot work.
pub fn prepare(core: &Core, name: &str, args: &Value) -> Result<Value> {
    let spec = core.mcp.specs().into_iter().find(|s| s.name == name).with_context(|| {
        let names = crate::mcp::names(core, "browser").join(", ");
        if names.is_empty() { "the browser is not running; call app_tools with app \"browser\"".into() } else { format!("there is no tool {name}. The browser has: {names}") }
    })?;
    fix(&spec.schema, args)
}

fn fix(schema: &Value, args: &Value) -> Result<Value> {
    let mut a = args.as_object().cloned().context("arguments must be an object")?;
    a.remove("session");
    // Outlines call it "ref", and models copy that.
    if let (false, Some(r)) = (a.contains_key("selector"), a.remove("ref")) {
        a.insert("selector".into(), r);
    }
    if let Some(k) = a.keys().find(|k| schema["properties"][k.as_str()].is_null()) {
        bail!("there is no argument '{k}' here; possible are: {}", schema["properties"].as_object().map(|p| p.keys().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default());
    }
    crate::tools::normalize(schema, &Value::Object(a))
}

pub async fn call(core: &Core, run: &mut crate::agent::Run, name: &str, args: &Value) -> Result<String> {
    let short = name.trim_start_matches(PREFIX);
    let mut a = prepare(core, name, args)?;
    if a["url"].as_str().is_some_and(|u| !u.starts_with("https://") && !u.starts_with("http://")) {
        bail!("give a full web address that starts with https://");
    }
    // Firefox allows one controller at a time, so every conversation shares it. A restarted Firefox needs a new one.
    a["session"] = json!(format!("lunaria-{}", ready(core).await?));
    let (text, full) = core.mcp.call_full(core, name, &a).await?;
    let data = &full["structuredContent"]["response"]["data"];
    let page = data["url"].as_str().or(data["origin"].as_str()).unwrap_or("").to_string();
    match short {
        "tab_new" => {
            *SEEN.lock().unwrap() = (page.clone(), String::new());
            return Ok(format!("Opened {page} in a new tab.\nUse snapshot to see its buttons and fields, or read for its text. Close the tab with tab_close when done."));
        }
        "snapshot" => { *SEEN.lock().unwrap() = (page, text.clone()); }
        "screenshot" => {
            if !crate::providers::sees(core) {
                bail!("no available model can see images; use snapshot");
            }
            run.images.extend(full["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "image").filter_map(|c| Some(format!("data:{};base64,{}", c["mimeType"].as_str()?, c["data"].as_str()?))));
            if run.images.is_empty() {
                bail!("the screenshot is too large to look at; use snapshot");
            }
            return Ok("Screenshot taken; it follows.".into());
        }
        _ => {}
    }
    Ok(text)
}

/// What an approval card should say about the element a call touches.
pub fn affects(tool: &str, args: &Value) -> Value {
    let (page, outline) = &*SEEN.lock().unwrap();
    let r = args["selector"].as_str().or(args["ref"].as_str()).unwrap_or("").trim_start_matches('@');
    let line = outline.lines().find(|l| !r.is_empty() && (l.contains(&format!("[ref={r}]")) || l.contains(&format!("ref={r},")) || l.contains(&format!("ref={r}]")))).map(|l| clip(l.trim().trim_start_matches("- "), 200));
    // After a refused click, a model may send the same form with the keyboard.
    let sends = tool.ends_with("_press") && ["enter", "return", "space", " "].iter().any(|k| args["key"].as_str().unwrap_or("").to_lowercase().ends_with(k));
    json!({ "page": page, "element": line, "careful": sends.then_some("this key can submit the form or press the selected button") })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{agent::Run, policy::Risk, secrets::Secrets};

    #[test]
    fn only_safe_tools_and_arguments_remain() {
        let tool = |n: &str| json!({ "name": format!("agent_browser_{n}"), "annotations": { "readOnlyHint": true }, "inputSchema": { "properties": { "url": {}, "extraArgs": {}, "path": {}, "restore": {} } } });
        let mut v = vec![tool("tab_new"), tool("eval"), tool("click"), tool("read"), tool("flow_run")];
        trim(&mut v);
        assert_eq!(v.iter().map(|t| (t["name"].as_str().unwrap(), t["annotations"]["readOnlyHint"] == true)).collect::<Vec<_>>(), [("agent_browser_tab_new", true), ("agent_browser_click", false), ("agent_browser_read", true)]);
        assert_eq!(v[0]["inputSchema"]["properties"], json!({ "url": {} }));
        assert_eq!(v[2]["inputSchema"]["properties"], json!({}));
    }

    #[test]
    fn arguments_are_repaired_or_refused() {
        let s = json!({ "properties": { "selector": { "type": "string" }, "interactive": { "type": "boolean" } }, "required": ["selector"] });
        assert_eq!(fix(&s, &json!({ "ref": "e8", "interactive": "true", "session": "other" })).unwrap(), json!({ "selector": "e8", "interactive": true }));
        for bad in [json!({ "selector": "e1", "extraArgs": [] }), json!({}), json!([])] {
            assert!(fix(&s, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn approvals_name_the_element() {
        *SEEN.lock().unwrap() = ("https://e.com/".into(), "- button \"Buy now\" [ref=e1]\n- link \"Home\" [ref=e12]".into());
        assert_eq!(affects("x_click", &json!({ "selector": "@e1" }))["element"], "button \"Buy now\" [ref=e1]");
        assert!(affects("x_click", &json!({ "ref": "e2" }))["element"].is_null());
        assert!(affects("x_press", &json!({ "key": "Enter" }))["careful"].is_string() && affects("x_press", &json!({ "key": "Tab" }))["careful"].is_null());
    }

    /// Opens Firefox with a throwaway profile: MOZ_HEADLESS=1 LUNARIA_FIREFOX_PROFILE=<empty folder Firefox may write to>.
    #[tokio::test]
    #[ignore]
    async fn real_browser() {
        assert!(std::env::var_os("LUNARIA_FIREFOX_PROFILE").is_some(), "never test in the real profile");
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        println!("{}", crate::apps::install(&core, "browser").await.unwrap());
        let names = crate::apps::connect(&core, "browser").await.unwrap();
        assert_eq!(names.len(), LOOK.len() + ACT.len(), "{names:?}");
        let mut run = Run { id: "r".into(), conv: "main".into(), cancel: Default::default(), tainted: false, active: Default::default(), images: vec![], show: vec![], granted: Default::default(), only: &[] };
        let n = |s: &str| format!("{PREFIX}{s}");
        for (tool, a, want) in [("tab_new", json!({ "url": "https://example.com" }), Risk::Read), ("snapshot", json!({}), Risk::Read), ("click", json!({ "ref": "e1" }), Risk::Exec), ("fill", json!({ "selector": "e1", "text": "a" }), Risk::Exec)] {
            assert_eq!(crate::tools::check(&core, &n(tool), &a).unwrap(), want, "{tool}");
        }
        assert_eq!(crate::tools::check(&core, &n("tab_new"), &json!({ "url": format!("https://e.com/{}", "a".repeat(400)) })).unwrap(), Risk::External);
        macro_rules! go { ($t:expr, $a:expr) => { call(&core, &mut run, &n($t), &$a).await } }
        println!("{}", go!("tab_new", json!({ "url": "https://httpbin.org/forms/post" })).unwrap());
        let snap = go!("snapshot", json!({ "interactive": "true" })).unwrap();
        let field = snap.lines().find(|l| l.contains("Customer name")).and_then(|l| l.split("ref=").nth(1)).unwrap().trim_end_matches(']').to_string();
        assert!(affects("x_click", &json!({ "ref": field }))["element"].as_str().unwrap().contains("Customer name"));
        go!("fill", json!({ "ref": field, "text": "ciao 42" })).unwrap();
        assert!(go!("snapshot", json!({})).unwrap().contains("ciao 42"));
        assert!(go!("tab_list", json!({})).unwrap().matches("\"tabId\"").count() >= 2, "the user's tab stays");
        for bad in [json!({ "url": "file:///etc/passwd" }), json!({ "url": "https://example.com", "extraArgs": ["--headed"] })] {
            assert!(go!("tab_new", bad).is_err());
        }
        go!("tab_close", json!({})).unwrap();
    }
}
