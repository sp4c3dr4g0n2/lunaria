//! The same interface inside Telegram. It listens only on this computer; a tunnel carries it to Telegram, and every request must be signed by Telegram for the paired owner.
use crate::{api, core::{now, Core, Ctx}, telegram};
use anyhow::{bail, Context, Result};
use axum::{body::Bytes, extract::{DefaultBodyLimit, Query, State}, http::{header, HeaderMap, StatusCode, Uri}, response::{IntoResponse, Response}, routing::{get, post}, Json, Router};
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use std::{collections::{HashMap, VecDeque}, future::IntoFuture, process::Stdio, sync::{Mutex, OnceLock}, time::Duration};
use tokio::io::{AsyncBufReadExt, BufReader};

type Assets = Box<dyn Fn(&str) -> Option<(Vec<u8>, String)> + Send + Sync>;

#[derive(Default)]
pub struct Remote {
    assets: OnceLock<Assets>,
    url: Mutex<Option<String>>,
    events: Mutex<(u64, VecDeque<(u64, Value)>)>,
    fresh: tokio::sync::Notify,
}

impl Remote {
    pub fn assets(&self, f: impl Fn(&str) -> Option<(Vec<u8>, String)> + Send + Sync + 'static) {
        let _ = self.assets.set(Box::new(f));
    }
    pub fn url(&self) -> Option<String> {
        self.url.lock().unwrap().clone()
    }
}

fn mac(key: &[u8], data: &[u8]) -> Hmac<Sha256> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("any key length works");
    m.update(data);
    m
}

/// Checks Telegram's signature (core.telegram.org/bots/webapps#validating-data-received-via-the-mini-app), its age and the account.
fn verify(init: &str, token: &str, owner: i64, at: i64) -> Result<()> {
    let url = reqwest::Url::parse(&format!("http://x/?{init}"))?;
    let mut pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let hash = pairs.iter().position(|p| p.0 == "hash").map(|i| pairs.remove(i).1).context("no signature")?;
    pairs.sort();
    let text = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n");
    let hash: Vec<u8> = (0..hash.len() / 2).filter_map(|i| u8::from_str_radix(hash.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    mac(&mac(b"WebAppData", token.as_bytes()).finalize().into_bytes(), text.as_bytes()).verify_slice(&hash).context("wrong signature")?;
    let of = |k: &str| pairs.iter().find(|p| p.0 == k).map(|p| p.1.as_str()).unwrap_or("");
    let age = at - of("auth_date").parse::<i64>().unwrap_or(0);
    if !(-300..86_400).contains(&age) {
        bail!("this session is too old; close and reopen the app");
    }
    if serde_json::from_str::<Value>(of("user")).unwrap_or_default()["id"].as_i64() != Some(owner) {
        bail!("this app belongs to someone else");
    }
    Ok(())
}

fn check(core: &Core, h: &HeaderMap) -> Result<()> {
    let owner = telegram::owner(core).context("Telegram is not paired")?;
    if core.setting("telegram")["enabled"] != true || core.setting("telegram")["app"] == false {
        bail!("the Telegram app is off");
    }
    verify(h.get("x-telegram-init-data").and_then(|v| v.to_str().ok()).unwrap_or(""), &core.secrets.require("telegram")?, owner, now())
}

async fn call(State(core): State<Ctx>, h: HeaderMap, body: Bytes) -> (StatusCode, Json<Value>) {
    if let Err(e) = check(&core, &h) {
        return (StatusCode::FORBIDDEN, Json(json!(format!("{e:#}"))));
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    let cmd = v["cmd"].as_str().unwrap_or("").to_string();
    let mic = cmd == "blackbox_start" || cmd == "live_start";
    let c = core.clone();
    // On its own, so that an installation goes on when the phone disconnects.
    let job = tokio::spawn(async move { api::dispatch(&c, &cmd, v["args"].clone()).await });
    // Cloudflare gives up after 100 seconds.
    match tokio::time::timeout(Duration::from_secs(90), job).await {
        Ok(Ok(Ok(v))) => {
            if mic {
                // People near the computer must know.
                core.notify("Microphone on", "Turned on from the phone.");
            }
            (StatusCode::OK, Json(v))
        }
        Ok(Ok(Err(e))) => (StatusCode::BAD_REQUEST, Json(json!(format!("{e:#}")))),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!(format!("{e}")))),
        Err(_) => (StatusCode::BAD_REQUEST, Json(json!("This takes longer. It goes on at the computer."))),
    }
}

/// Events after a number, waiting up to 25 seconds for the first. Free Cloudflare tunnels do not carry event streams.
async fn poll(State(core): State<Ctx>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> (StatusCode, Json<Value>) {
    if let Err(e) = check(&core, &h) {
        return (StatusCode::FORBIDDEN, Json(json!(format!("{e:#}"))));
    }
    let after = q.get("after").and_then(|a| a.parse::<u64>().ok());
    let wake = core.remote.fresh.notified();
    let take = || {
        let e = core.remote.events.lock().unwrap();
        let Some(after) = after else { return Some(json!({ "last": e.0, "events": [{ "kind": "lagged" }] })) };
        // Older than what is kept, or from before a restart: the page reloads everything.
        if after > e.0 || e.1.front().is_some_and(|f| f.0 > after + 1) {
            return Some(json!({ "last": e.0, "events": [{ "kind": "lagged" }] }));
        }
        let new: Vec<&Value> = e.1.iter().filter(|x| x.0 > after).map(|x| &x.1).collect();
        (!new.is_empty()).then(|| json!({ "last": e.0, "events": new }))
    };
    if let Some(v) = take() {
        return (StatusCode::OK, Json(v));
    }
    let _ = tokio::time::timeout(Duration::from_secs(25), wake).await;
    (StatusCode::OK, Json(take().unwrap_or_else(|| json!({ "last": after, "events": [] }))))
}

async fn page(State(core): State<Ctx>, uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    match core.remote.assets.get().and_then(|f| f(path)) {
        Some((bytes, mime)) => ([
            (header::CONTENT_TYPE, mime.as_str()), (header::X_CONTENT_TYPE_OPTIONS, "nosniff"), (header::REFERRER_POLICY, "no-referrer"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'self'; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; font-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors https://web.telegram.org https://*.web.telegram.org"),
        ], bytes).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn router(core: Ctx) -> Router {
    Router::new().route("/api/call", post(call)).route("/api/poll", get(poll)).fallback(get(page)).layer(DefaultBodyLimit::max(16_000_000)).with_state(core)
}

fn wanted(core: &Core) -> bool {
    let t = core.setting("telegram");
    t["enabled"] == true && t["app"] != false && core.setting("_telegram_app") == true && telegram::owner(core).is_some() && core.remote.assets.get().is_some()
}

/// Keeps the app reachable once the owner has asked for it with /app. Nothing is published before that.
pub async fn serve(core: Ctx) {
    let (c, mut rx) = (core.clone(), core.events.subscribe());
    tokio::spawn(async move {
        loop {
            let ev = match rx.recv().await {
                Ok(ev) => ev,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => json!({ "kind": "lagged" }),
                Err(_) => return,
            };
            let mut e = c.remote.events.lock().unwrap();
            e.0 += 1;
            let n = e.0;
            e.1.push_back((n, ev));
            if e.1.len() > 600 {
                e.1.pop_front();
            }
            drop(e);
            c.remote.fresh.notify_waiters();
        }
    });
    let mut wait = 5;
    loop {
        if wanted(&core) {
            let t = std::time::Instant::now();
            if let Err(e) = publish(&core).await {
                eprintln!("telegram app: {e:#}");
            }
            close();
            *core.remote.url.lock().unwrap() = None;
            core.emit("remote", json!({ "url": null }));
            wait = if t.elapsed() > Duration::from_secs(600) { 5 } else { (wait * 2).min(300) };
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

/// Waits until the new name exists. It asks over HTTPS, because a phone or system that asks too early remembers "unknown" for minutes.
async fn known(core: &Core, url: &str) {
    for _ in 0..45 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let r = core.http.get("https://cloudflare-dns.com/dns-query").query(&[("name", url.trim_start_matches("https://")), ("type", "A")]).header("accept", "application/dns-json").timeout(Duration::from_secs(8)).send().await;
        if let Ok(r) = r {
            if r.json::<Value>().await.is_ok_and(|v| v["Answer"].as_array().is_some_and(|a| !a.is_empty())) {
                return;
            }
        }
    }
}

static TUNNEL: Mutex<Option<tokio::process::Child>> = Mutex::new(None);

/// Ends the tunnel. Needed on exit too, because a process that exits drops nothing.
pub fn close() {
    TUNNEL.lock().unwrap().take();
}

async fn publish(core: &Ctx) -> Result<()> {
    let bin = telegram::tunnel(core).await?;
    let l = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = l.local_addr()?.port();
    let server = axum::serve(l, router(core.clone())).into_future();
    // A tunnel that outlives Lunaria could expose whatever takes its port next. setpriv ends it even after a crash.
    let mut cmd = match crate::tools::which("setpriv").filter(|_| cfg!(target_os = "linux")) {
        Some(p) => { let mut c = tokio::process::Command::new(p); c.args(["--pdeathsig", "TERM"]).arg(bin); c }
        None => tokio::process::Command::new(bin),
    };
    let mut tunnel = cmd.args(["tunnel", "--no-autoupdate", "--url", &format!("http://127.0.0.1:{port}")])
        // A tunnel the user set up for something else must not change this one.
        .env("HOME", &core.data).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true).spawn()?;
    let mut lines = BufReader::new(tunnel.stderr.take().context("no tunnel output")?).lines();
    *TUNNEL.lock().unwrap() = Some(tunnel);
    core.audit("system", "telegram app", "external", "published", "through a Cloudflare tunnel");
    let read = async {
        while let Ok(Some(l)) = lines.next_line().await {
            let found = l.split_whitespace().find(|w| w.starts_with("https://") && w.ends_with(".trycloudflare.com"));
            if let Some(u) = found.filter(|_| core.remote.url().is_none()) {
                known(core, u).await;
                *core.remote.url.lock().unwrap() = Some(u.into());
                core.emit("remote", json!({ "url": u }));
            }
        }
        bail!("the tunnel stopped")
    };
    let off = async {
        while wanted(core) {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    };
    tokio::select! { r = server => Ok(r?), r = read => r, _ = off => Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;

    fn signed(token: &str, user: i64, at: i64) -> String {
        let pairs = [("auth_date", at.to_string()), ("query_id", "A+b/c=".into()), ("user", json!({ "id": user, "first_name": "Ann & Co" }).to_string())];
        let text = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n");
        let hash: String = mac(&mac(b"WebAppData", token.as_bytes()).finalize().into_bytes(), text.as_bytes()).finalize().into_bytes().iter().map(|b| format!("{b:02x}")).collect();
        let mut u = reqwest::Url::parse("http://x/").unwrap();
        u.query_pairs_mut().extend_pairs(pairs.iter()).append_pair("hash", &hash);
        u.query().unwrap().into()
    }

    #[tokio::test]
    async fn only_signed_owner_requests_pass() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        core.secrets.set("telegram", "1:tok").unwrap();
        core.remote.assets(|p| (p == "index.html").then(|| (b"<html>".to_vec(), "text/html".into())));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(axum::serve(l, router(core.clone())).into_future());
        let ask = |init: String, body: Value| { let (c, u) = (core.http.clone(), format!("{base}/api/call")); async move { let r = c.post(u).header("x-telegram-init-data", init).json(&body).send().await.unwrap(); (r.status().as_u16(), r.json::<Value>().await.unwrap()) } };
        let state = json!({ "cmd": "state", "args": {} });
        assert_eq!(ask(signed("1:tok", 7, now()), state.clone()).await.0, 403, "nobody is paired");
        core.set_setting("_telegram_owner", &json!({ "id": 7 })).unwrap();
        assert_eq!(ask(signed("1:tok", 7, now()), state.clone()).await.0, 403, "Telegram is off");
        core.set_setting("telegram", &json!({ "enabled": true })).unwrap();
        assert!(!wanted(&core), "the owner has not asked for the app");
        core.set_setting("_telegram_app", &json!(true)).unwrap();
        assert!(wanted(&core));
        assert_eq!(ask(signed("1:tok", 7, now()), state.clone()).await.0, 200);
        for bad in [signed("1:tok", 8, now()), signed("2:tok", 7, now()), signed("1:tok", 7, now() - 90_000), signed("1:tok", 7, now()).replace("Ann", "Bob"), String::new()] {
            assert_eq!(ask(bad, state.clone()).await.0, 403);
        }
        for cmd in [json!({ "cmd": "secret_set", "args": { "name": "email", "value": "x" } }), json!({ "cmd": "setting_set", "args": { "key": "autonomy", "value": "auto" } })] {
            assert_eq!(ask(signed("1:tok", 8, now()), cmd.clone()).await.0, 403, "only the owner");
            assert_eq!(core.setting("autonomy"), "balanced");
            assert_eq!(ask(signed("1:tok", 7, now()), cmd).await.0, 200);
            core.set_setting("autonomy", &json!("balanced")).unwrap();
        }
        assert!(core.secrets.get("email").unwrap().is_some());
        let page = core.http.get(&base).send().await.unwrap();
        assert!(page.headers()["content-security-policy"].to_str().unwrap().contains("web.telegram.org") && page.text().await.unwrap() == "<html>");
    }

    /// Through the real Cloudflare network. Give the folder of an installed cloudflared in CLOUDFLARED.
    #[tokio::test]
    #[ignore]
    async fn real_tunnel() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        let apps = core.data.join("apps");
        std::fs::create_dir_all(&apps).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(std::env::var("CLOUDFLARED").unwrap(), apps.join("cloudflared")).unwrap();
        core.secrets.set("telegram", "1:tok").unwrap();
        for (k, v) in [("telegram", json!({ "enabled": true, "app": true })), ("_telegram_owner", json!({ "id": 7 })), ("_telegram_app", json!(true))] {
            core.set_setting(k, &v).unwrap();
        }
        core.remote.assets(|p| std::fs::read(std::path::Path::new("../dist").join(p)).ok().map(|b| (b, "text/html".into())));
        tokio::spawn(serve(core.clone()));
        let url = loop {
            if let Some(u) = core.remote.url() { break u }
            tokio::time::sleep(Duration::from_millis(300)).await;
        };
        let get = |p: String, init: String| { let c = core.http.clone(); async move {
            for _ in 0..15 {
                if let Ok(r) = c.get(&p).header("x-telegram-init-data", &init).send().await { return (r.status().as_u16(), r.text().await.unwrap_or_default()) }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            (0, String::new())
        } };
        let page = get(url.clone(), String::new()).await;
        assert!(page.1.contains("Lunaria"), "{page:?}");
        assert_eq!(get(format!("{url}/api/poll"), signed("1:other", 7, now())).await.0, 403);
        assert_eq!(get(format!("{url}/api/poll"), signed("1:tok", 7, now())).await.0, 200);
        let (wait, later) = (get(format!("{url}/api/poll?after={}", core.remote.events.lock().unwrap().0), signed("1:tok", 7, now())), async { tokio::time::sleep(Duration::from_secs(2)).await; core.emit("hello", json!(1)); });
        let (r, _) = tokio::join!(wait, later);
        assert!(r.1.contains("hello"), "{r:?}");
        core.set_setting("_telegram_app", &json!(false)).unwrap();
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert!(core.remote.url().is_none(), "the tunnel closes when it is no longer wanted");
    }
}
