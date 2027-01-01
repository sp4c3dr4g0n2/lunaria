//! Email, Telegram, WhatsApp Cloud API, Discord and SIP behind one message store.
use crate::{automations, core::{clip, new_id, now, Core, Ctx}, files, providers::checked, tools::{untrusted, which}};
use anyhow::{bail, Context, Result};
use lettre::{message::{header::ContentType, Attachment, MultiPart, SinglePart}, transport::smtp::authentication::Credentials, AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use mailparse::MailHeaderMap;
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, time::Duration};

pub const CHANNELS: [&str; 4] = ["email", "telegram", "whatsapp", "discord"];
const MAX_ATTACHMENT: usize = 25_000_000;

#[derive(Default)]
pub struct Incoming {
    pub channel: &'static str,
    pub external_id: String,
    pub thread: String,
    pub sender: String,
    pub recipient: String,
    pub subject: String,
    pub body: String,
    pub ts: i64,
    pub attachments: Vec<Value>,
}

/// Stores a message once. New ones notify and trigger automations.
pub fn store(core: &Core, m: Incoming) -> Result<bool> {
    let contact = core.one("SELECT contact_id FROM contact_handles WHERE channel=? AND address=?", &[&m.channel, &m.sender.to_lowercase()])?.and_then(|c| c["contact_id"].as_i64());
    let n = core.exec("INSERT OR IGNORE INTO comms(channel,external_id,thread,sender,recipient,subject,body,direction,attachments,contact_id,ts) VALUES(?,?,?,?,?,?,?,'in',?,?,?)",
        &[&m.channel, &m.external_id, &m.thread, &m.sender, &m.recipient, &m.subject, &m.body, &json!(m.attachments).to_string(), &contact, &m.ts])?;
    if n == 1 {
        core.changed("comms");
        if m.ts > now() - 86400 {
            core.notify(&format!("{}: {}", m.channel, m.sender), if m.subject.is_empty() { &m.body } else { &m.subject });
            automations::fire(core, "message.received", &format!("{} from {}\n{}\n{}", m.channel, m.sender, m.subject, clip(&m.body, 3000)));
        }
    }
    Ok(n == 1)
}

/// Saves a received file under the workspace with a harmless name.
fn save_attachment(core: &Core, channel: &str, name: &str, bytes: &[u8]) -> Result<Value> {
    if bytes.len() > MAX_ATTACHMENT {
        bail!("attachment is larger than 25 MB");
    }
    let clean: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' }).take(120).collect();
    let clean = clean.trim_matches(['.', ' ']);
    let dir = core.workspace.join("attachments").join(channel).join(new_id());
    std::fs::create_dir_all(&dir)?;
    let p = dir.join(if clean.is_empty() { "file" } else { clean });
    std::fs::write(&p, bytes)?;
    Ok(json!({ "name": clean, "path": p, "size": bytes.len() }))
}

async fn body_bytes(r: reqwest::Response) -> Result<Vec<u8>> {
    if r.content_length().unwrap_or(0) as usize > MAX_ATTACHMENT {
        bail!("attachment is larger than 25 MB");
    }
    Ok(r.bytes().await.map_err(|e| anyhow::anyhow!("download broke: {}", e.without_url()))?.to_vec())
}

fn enabled(core: &Core, ch: &str) -> bool {
    core.setting(ch)["enabled"] == true
}

pub async fn sync(core: &Ctx) -> Value {
    let mut out = serde_json::Map::new();
    for ch in ["email", "discord"] {
        if !enabled(core, ch) {
            continue;
        }
        let r = match ch {
            "email" => sync_email(core).await,
            _ => sync_discord(core).await,
        };
        out.insert(ch.into(), match r {
            Ok(n) => json!({ "new": n }),
            Err(e) => json!({ "error": format!("{e:#}") }),
        });
    }
    // Telegram has its own connection; only one may read a bot's messages.
    if enabled(core, "telegram") {
        out.insert("telegram".into(), crate::telegram::state(core));
    }
    let v = Value::Object(out);
    let _ = core.set_setting("_sync", &json!({ "ts": now(), "result": v }));
    v
}

pub async fn poller(core: Ctx) {
    loop {
        if CHANNELS.iter().any(|c| enabled(&core, c)) {
            sync(&core).await;
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

// ---------------------------------------------------------------- email

pub fn parse_email(raw: &[u8]) -> Result<(Incoming, Vec<(String, Vec<u8>)>)> {
    let m = mailparse::parse_mail(raw)?;
    let h = |k: &str| m.headers.get_first_value(k).unwrap_or_default();
    let from = mailparse::addrparse(&h("From")).ok().and_then(|a| a.extract_single_info()).map(|i| i.addr).unwrap_or_else(|| h("From"));
    let id = h("Message-ID").trim().to_string();
    let first_ref = h("References").split_whitespace().next().map(str::to_owned).or_else(|| Some(h("In-Reply-To")).filter(|s| !s.is_empty())).unwrap_or_else(|| id.clone());
    let (mut plain, mut html, mut files) = (String::new(), String::new(), Vec::new());
    fn walk(p: &mailparse::ParsedMail, plain: &mut String, html: &mut String, files: &mut Vec<(String, Vec<u8>)>) {
        let d = p.get_content_disposition();
        let name = d.params.get("filename").or(p.ctype.params.get("name"));
        if d.disposition == mailparse::DispositionType::Attachment || (name.is_some() && !p.ctype.mimetype.starts_with("text/")) {
            if let Ok(b) = p.get_body_raw() {
                files.push((name.cloned().unwrap_or_else(|| "attachment".into()), b));
            }
        } else if p.ctype.mimetype == "text/plain" {
            plain.push_str(&p.get_body().unwrap_or_default());
        } else if p.ctype.mimetype == "text/html" {
            html.push_str(&p.get_body().unwrap_or_default());
        }
        p.subparts.iter().for_each(|s| walk(s, plain, html, files));
    }
    walk(&m, &mut plain, &mut html, &mut files);
    let body = if plain.trim().is_empty() { crate::web::html_text(&html).1 } else { plain };
    let ts = mailparse::dateparse(&h("Date")).unwrap_or_else(|_| now());
    Ok((Incoming { channel: "email", external_id: id, thread: first_ref, sender: from, recipient: h("To"), subject: h("Subject"), body: clip(body.trim(), 60_000), ts, attachments: vec![] }, files))
}

fn imap_fetch(cfg: &Value, password: &str, last: (u32, u32)) -> Result<(u32, u32, Vec<Vec<u8>>)> {
    let (host, port) = (cfg["imap_host"].as_str().unwrap_or(""), cfg["imap_port"].as_u64().unwrap_or(993) as u16);
    let mut tcp = Err(anyhow::anyhow!("{host} has no address"));
    // Every address is tried, because the first is often IPv6 on a network without it.
    for addr in std::net::ToSocketAddrs::to_socket_addrs(&(host, port)).with_context(|| format!("cannot find {host}"))? {
        tcp = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(15)).with_context(|| format!("cannot connect to {host}"));
        if tcp.is_ok() {
            break;
        }
    }
    let tcp = tcp?;
    tcp.set_read_timeout(Some(Duration::from_secs(60)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(30)))?;
    let tls = native_tls::TlsConnector::new()?.connect(host, tcp).context("secure connection to the mail server failed")?;
    let mut client = imap::Client::new(tls);
    client.read_greeting()?;
    let mut s = client.login(cfg["address"].as_str().unwrap_or(""), password).map_err(|e| anyhow::anyhow!("mail login failed: {}", e.0))?;
    // EXAMINE opens the inbox read-only, so syncing never marks mail as read.
    let boxinfo = s.examine("INBOX")?;
    let validity = boxinfo.uid_validity.unwrap_or(0);
    let first = validity != last.0;
    let query = if first { format!("SINCE {}", (chrono::Utc::now() - chrono::Duration::days(14)).format("%d-%b-%Y")) } else { format!("UID {}:*", last.1 + 1) };
    let mut uids: Vec<u32> = s.uid_search(query)?.into_iter().filter(|u| first || *u > last.1).collect();
    uids.sort_unstable();
    // The first sync takes the newest 100; later ones go oldest first so that nothing is skipped.
    let batch: Vec<u32> = if first { uids.iter().rev().take(100).rev().copied().collect() } else { uids.into_iter().take(100).collect() };
    let mut out = Vec::new();
    for u in &batch {
        let size = s.uid_fetch(u.to_string(), "RFC822.SIZE")?.iter().next().and_then(|f| f.size).unwrap_or(0);
        let part = if size as usize > MAX_ATTACHMENT { "BODY.PEEK[HEADER]" } else { "BODY.PEEK[]" };
        for f in s.uid_fetch(u.to_string(), part)?.iter() {
            if let Some(b) = f.body().or(f.header()) {
                out.push(b.to_vec());
            }
        }
    }
    let _ = s.logout();
    Ok((validity, batch.last().copied().unwrap_or(if first { 0 } else { last.1 }), out))
}

async fn sync_email(core: &Ctx) -> Result<usize> {
    let (cfg, password) = (core.setting("email"), core.secrets.require("email")?);
    let st = core.setting("_imap");
    let last = (st["validity"].as_u64().unwrap_or(0) as u32, st["uid"].as_u64().unwrap_or(0) as u32);
    let (validity, uid, raw) = tokio::task::spawn_blocking(move || imap_fetch(&cfg, &password, last)).await??;
    let mut n = 0;
    for r in raw {
        let Ok((mut m, files)) = parse_email(&r) else { continue };
        if m.external_id.is_empty() {
            use sha2::Digest;
            m.external_id = format!("{:x}", sha2::Sha256::digest(&r));
        }
        if core.one("SELECT id FROM comms WHERE channel='email' AND external_id=?", &[&m.external_id])?.is_some() {
            continue;
        }
        m.attachments = files.iter().filter_map(|(name, b)| save_attachment(core, "email", name, b).ok()).collect();
        n += store(core, m)? as usize;
    }
    // Saved last: a crash repeats messages, which the unique id absorbs, instead of losing them.
    core.set_setting("_imap", &json!({ "validity": validity, "uid": uid }))?;
    Ok(n)
}

async fn send_email(core: &Core, m: &Outgoing) -> Result<String> {
    let cfg = core.setting("email");
    let from = cfg["address"].as_str().unwrap_or("");
    let id = format!("<{}@velatura.local>", uuid::Uuid::new_v4());
    let mut b = lettre::Message::builder().from(from.parse().context("your email address is not valid")?).subject(&m.subject).message_id(Some(id.clone()));
    for to in m.to.split([',', ';']).map(str::trim).filter(|t| !t.is_empty()) {
        b = b.to(to.parse().with_context(|| format!("'{to}' is not a valid email address"))?);
    }
    if let Some(r) = &m.reply_id {
        b = b.in_reply_to(r.clone()).references(if *r == m.thread { r.clone() } else { format!("{} {r}", m.thread) });
    }
    let text = SinglePart::plain(m.body.clone());
    let mail = if m.files.is_empty() { b.singlepart(text)? } else {
        let mut mp = MultiPart::mixed().singlepart(text);
        for f in &m.files {
            mp = mp.singlepart(Attachment::new(file_name(f)).body(std::fs::read(f)?, ContentType::parse("application/octet-stream")?));
        }
        b.multipart(mp)?
    };
    let (host, port) = (cfg["smtp_host"].as_str().unwrap_or(""), cfg["smtp_port"].as_u64().unwrap_or(465) as u16);
    // Port 465 is TLS from the start; every other port must upgrade. Plain connections are never used.
    let t = if port == 465 { AsyncSmtpTransport::<Tokio1Executor>::relay(host)? } else { AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)? };
    t.port(port).credentials(Credentials::new(from.into(), core.secrets.require("email")?)).timeout(Some(Duration::from_secs(60))).build().send(mail).await.context("the mail server did not accept the message")?;
    Ok(id)
}

// ---------------------------------------------------------------- telegram

/// `_telegram_api` exists for tests, which use a local stand-in.
fn telegram_host(core: &Core) -> String {
    core.setting("_telegram_api").as_str().unwrap_or("https://api.telegram.org").to_string()
}

pub async fn telegram(core: &Core, method: &str, body: Value) -> Result<Value> {
    let v: Value = checked(core.http.post(format!("{}/bot{}/{method}", telegram_host(core), core.secrets.require("telegram")?)).json(&body).send().await).await.context("Telegram")?.json().await?;
    Ok(v["result"].clone())
}

fn text_of(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// Downloads what a message carries into the workspace.
pub async fn telegram_files(core: &Core, m: &Value) -> Vec<Value> {
    let mut files = Vec::new();
    let photo = m["photo"].as_array().and_then(|p| p.last()).cloned().unwrap_or_default();
    for (f, fallback) in [(&m["document"], "document"), (&photo, "photo.jpg"), (&m["voice"], "voice.ogg"), (&m["audio"], "audio.mp3"), (&m["video"], "video.mp4")] {
        let Some(fid) = f["file_id"].as_str() else { continue };
        let got = async {
            let info = telegram(core, "getFile", json!({ "file_id": fid })).await?;
            let url = format!("{}/file/bot{}/{}", telegram_host(core), core.secrets.require("telegram")?, info["file_path"].as_str().context("no file path")?);
            save_attachment(core, "telegram", f["file_name"].as_str().unwrap_or(fallback), &body_bytes(checked(core.http.get(url).send().await).await?).await?)
        }.await;
        files.push(got.unwrap_or_else(|e| json!({ "name": fallback, "error": format!("{e:#}") })));
    }
    files
}

/// Stores a message that someone other than the owner sent to the bot.
pub async fn telegram_incoming(core: &Core, m: &Value) -> Result<bool> {
    let attachments = telegram_files(core, m).await;
    let chat = m["chat"]["id"].to_string();
    let who = m["from"]["username"].as_str().map(|u| format!("@{u}")).unwrap_or_else(|| format!("{} {}", text_of(&m["from"]["first_name"]), text_of(&m["from"]["last_name"])).trim().to_string());
    store(core, Incoming { channel: "telegram", external_id: format!("{chat}:{}", m["message_id"]), thread: chat, sender: who, recipient: "me".into(),
        subject: text_of(&m["chat"]["title"]), body: m["text"].as_str().or(m["caption"].as_str()).unwrap_or("").into(), ts: m["date"].as_i64().unwrap_or_else(now), attachments })
}

// ---------------------------------------------------------------- discord

const DISCORD: &str = "https://discord.com/api/v10";

async fn sync_discord(core: &Core) -> Result<usize> {
    let auth = format!("Bot {}", core.secrets.require("discord")?);
    let me: Value = checked(core.http.get(format!("{DISCORD}/users/@me")).header("authorization", &auth).send().await).await.context("Discord")?.json().await?;
    let mut n = 0;
    for ch in core.setting("discord")["channels"].as_str().unwrap_or("").split([',', ' ']).filter(|c| !c.is_empty() && c.chars().all(|x| x.is_ascii_digit())) {
        let key = format!("_discord_{ch}");
        let mut req = core.http.get(format!("{DISCORD}/channels/{ch}/messages")).query(&[("limit", "100")]).header("authorization", &auth);
        if let Some(after) = core.setting(&key).as_str() {
            req = req.query(&[("after", after)]);
        }
        let mut msgs: Vec<Value> = checked(req.send().await).await.with_context(|| format!("Discord channel {ch}"))?.json().await?;
        msgs.sort_by_key(|m| m["id"].as_str().and_then(|s| s.parse::<u64>().ok()));
        for m in &msgs {
            if m["author"]["id"] != me["id"] {
                let mut files = Vec::new();
                for a in m["attachments"].as_array().into_iter().flatten() {
                    let name = text_of(&a["filename"]);
                    let got = async { save_attachment(core, "discord", &name, &body_bytes(checked(core.http.get(text_of(&a["url"])).send().await).await?).await?) }.await;
                    files.push(got.unwrap_or_else(|e| json!({ "name": name, "error": format!("{e:#}") })));
                }
                let ts = m["timestamp"].as_str().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map(|t| t.timestamp()).unwrap_or_else(now);
                n += store(core, Incoming { channel: "discord", external_id: text_of(&m["id"]), thread: ch.into(), sender: text_of(&m["author"]["username"]), recipient: ch.into(), subject: String::new(), body: text_of(&m["content"]), ts, attachments: files })? as usize;
            }
            core.set_setting(&key, &m["id"])?;
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------- whatsapp

fn graph(core: &Core, path: &str) -> String {
    match core.setting("whatsapp")["api_version"].as_str().filter(|v| !v.is_empty()) {
        Some(v) => format!("https://graph.facebook.com/{v}/{path}"),
        None => format!("https://graph.facebook.com/{path}"),
    }
}

pub fn signature_ok(secret: &str, body: &[u8], header: &str) -> bool {
    use hmac::Mac;
    let Some(hex) = header.strip_prefix("sha256=").filter(|h| h.len() == 64 && h.is_ascii()) else { return false };
    let Ok(sig) = (0..64).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16)).collect::<Result<Vec<u8>, _>>() else { return false };
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).expect("any key length works");
    mac.update(body);
    mac.verify_slice(&sig).is_ok()
}

async fn whatsapp_incoming(core: &Core, v: &Value) -> Result<()> {
    for val in v["entry"].as_array().into_iter().flatten().flat_map(|e| e["changes"].as_array().cloned().unwrap_or_default()).map(|c| c["value"].clone()) {
        for m in val["messages"].as_array().into_iter().flatten() {
            let kind = text_of(&m["type"]);
            let mut files = Vec::new();
            if let Some(id) = m[&kind]["id"].as_str() {
                let token = core.secrets.require("whatsapp")?;
                let got = async {
                    let info: Value = checked(core.http.get(graph(core, id)).bearer_auth(&token).send().await).await?.json().await?;
                    save_attachment(core, "whatsapp", m[&kind]["filename"].as_str().unwrap_or(&kind), &body_bytes(checked(core.http.get(text_of(&info["url"])).bearer_auth(&token).send().await).await?).await?)
                }.await;
                files.push(got.unwrap_or_else(|e| json!({ "name": kind, "error": format!("{e:#}") })));
            }
            let from = text_of(&m["from"]);
            let body = m["text"]["body"].as_str().or(m[&kind]["caption"].as_str()).map(str::to_owned).unwrap_or_else(|| format!("[{kind}]"));
            store(core, Incoming { channel: "whatsapp", external_id: text_of(&m["id"]), thread: from.clone(), sender: from, recipient: "me".into(), subject: String::new(), body, ts: m["timestamp"].as_str().and_then(|t| t.parse().ok()).unwrap_or_else(now), attachments: files })?;
        }
    }
    Ok(())
}

/// Meta delivers WhatsApp messages only to a public HTTPS address, so this local listener needs a tunnel in front.
pub async fn webhook(core: Ctx) -> Result<()> {
    use axum::{body::Bytes, extract::{Query, State}, http::{HeaderMap, StatusCode}, routing::get};
    use std::collections::HashMap;
    async fn verify(State(core): State<Ctx>, Query(q): Query<HashMap<String, String>>) -> (StatusCode, String) {
        let want = core.secrets.get("whatsapp_verify").ok().flatten().filter(|s| !s.is_empty());
        if want.is_some() && q.get("hub.verify_token") == want.as_ref() { (StatusCode::OK, q.get("hub.challenge").cloned().unwrap_or_default()) } else { (StatusCode::FORBIDDEN, String::new()) }
    }
    async fn receive(State(core): State<Ctx>, h: HeaderMap, body: Bytes) -> StatusCode {
        let sig = h.get("x-hub-signature-256").and_then(|v| v.to_str().ok()).unwrap_or("");
        match core.secrets.get("whatsapp_app_secret").ok().flatten() {
            Some(s) if !s.is_empty() && signature_ok(&s, &body, sig) => {}
            _ => return StatusCode::FORBIDDEN,
        }
        let Ok(v) = serde_json::from_slice::<Value>(&body) else { return StatusCode::BAD_REQUEST };
        match whatsapp_incoming(&core, &v).await {
            Ok(()) => StatusCode::OK,
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
    let port = core.setting("whatsapp")["webhook_port"].as_u64().unwrap_or(8787) as u16;
    let app = axum::Router::new().route("/webhook", get(verify).post(receive)).with_state(core);
    let l = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.with_context(|| format!("port {port} is in use"))?;
    Ok(axum::serve(l, app).await?)
}

// ---------------------------------------------------------------- sending

#[derive(Default)]
struct Outgoing {
    channel: String,
    to: String,
    subject: String,
    body: String,
    files: Vec<PathBuf>,
    reply_id: Option<String>,
    thread: String,
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into())
}

fn outgoing(core: &Core, a: &Value) -> Result<Outgoing> {
    let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
    let mut m = Outgoing { channel: s("channel"), to: s("to"), subject: s("subject"), body: s("body"), ..Default::default() };
    for f in a["attachments"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let p = files::resolve(core, f)?;
        if !p.is_file() {
            bail!("attachment {} does not exist", p.display());
        }
        m.files.push(p);
    }
    if let Some(id) = a["reply_to"].as_i64() {
        let o = core.one("SELECT * FROM comms WHERE id=?", &[&id])?.context("the message to reply to does not exist")?;
        m.channel = text_of(&o["channel"]);
        m.thread = text_of(&o["thread"]);
        m.reply_id = Some(text_of(&o["external_id"]));
        if m.to.is_empty() {
            m.to = if m.channel == "email" { text_of(&o["sender"]) } else { m.thread.clone() };
        }
        if m.subject.is_empty() && m.channel == "email" {
            let t = text_of(&o["subject"]);
            m.subject = if t.to_lowercase().starts_with("re:") { t } else { format!("Re: {t}") };
        }
    }
    if !CHANNELS.contains(&m.channel.as_str()) {
        bail!("channel must be one of {}", CHANNELS.join(", "));
    }
    if m.to.trim().is_empty() {
        bail!("no recipient given");
    }
    if m.body.trim().is_empty() && m.files.is_empty() {
        bail!("the message is empty");
    }
    if m.thread.is_empty() {
        m.thread = m.to.clone();
    }
    Ok(m)
}

fn parts(m: &Outgoing) -> Result<Vec<reqwest::multipart::Part>> {
    m.files.iter().map(|f| Ok(reqwest::multipart::Part::bytes(std::fs::read(f)?).file_name(file_name(f)))).collect()
}

async fn deliver(core: &Core, m: &Outgoing) -> Result<String> {
    if !enabled(core, &m.channel) {
        bail!("{} is not set up; the user can connect it in Settings", m.channel);
    }
    match m.channel.as_str() {
        "email" => send_email(core, m).await,
        "telegram" => {
            let mut id = String::new();
            if !m.body.trim().is_empty() {
                let chars: Vec<char> = m.body.chars().collect();
                for part in chars.chunks(4000) {
                    let r = telegram(core, "sendMessage", json!({ "chat_id": m.to, "text": part.iter().collect::<String>() })).await?;
                    id = format!("{}:{}", r["chat"]["id"], r["message_id"]);
                }
            }
            for part in parts(m)? {
                let form = reqwest::multipart::Form::new().text("chat_id", m.to.clone()).part("document", part);
                let v: Value = checked(core.http.post(format!("https://api.telegram.org/bot{}/sendDocument", core.secrets.require("telegram")?)).multipart(form).send().await).await?.json().await?;
                id = format!("{}:{}", v["result"]["chat"]["id"], v["result"]["message_id"]);
            }
            Ok(id)
        }
        "discord" => {
            if !m.to.chars().all(|c| c.is_ascii_digit()) {
                bail!("Discord needs a numeric channel ID");
            }
            // Mentions stay plain text, so a message can never ping a whole server by accident.
            let mut form = reqwest::multipart::Form::new().text("payload_json", json!({ "content": clip(&m.body, 1900), "allowed_mentions": { "parse": [] } }).to_string());
            for (i, part) in parts(m)?.into_iter().enumerate() {
                form = form.part(format!("files[{i}]"), part);
            }
            let v: Value = checked(core.http.post(format!("{DISCORD}/channels/{}/messages", m.to)).header("authorization", format!("Bot {}", core.secrets.require("discord")?)).multipart(form).send().await).await?.json().await?;
            Ok(text_of(&v["id"]))
        }
        _ => {
            let (token, phone) = (core.secrets.require("whatsapp")?, text_of(&core.setting("whatsapp")["phone_number_id"]));
            let to: String = m.to.chars().filter(char::is_ascii_digit).collect();
            let mut bodies = Vec::new();
            if !m.body.trim().is_empty() {
                bodies.push(json!({ "messaging_product": "whatsapp", "to": to, "type": "text", "text": { "body": m.body } }));
            }
            for (f, part) in m.files.iter().zip(parts(m)?) {
                let form = reqwest::multipart::Form::new().text("messaging_product", "whatsapp").part("file", part.mime_str(mime(f))?);
                let v: Value = checked(core.http.post(graph(core, &format!("{phone}/media"))).bearer_auth(&token).multipart(form).send().await).await?.json().await?;
                bodies.push(json!({ "messaging_product": "whatsapp", "to": to, "type": "document", "document": { "id": v["id"], "filename": file_name(f) } }));
            }
            let mut id = String::new();
            for b in bodies {
                let v: Value = checked(core.http.post(graph(core, &format!("{phone}/messages"))).bearer_auth(&token).json(&b).send().await).await.context("WhatsApp (free-form messages work only within 24 hours of the contact's last message)")?.json().await?;
                id = text_of(&v["messages"][0]["id"]);
            }
            Ok(id)
        }
    }
}

fn mime(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "text/plain",
    }
}

fn insert(core: &Core, m: &Outgoing, direction: &str, status: &str) -> Result<i64> {
    let files: Vec<Value> = m.files.iter().map(|f| json!({ "name": file_name(f), "path": f })).collect();
    let contact = core.one("SELECT contact_id FROM contact_handles WHERE channel=? AND address=?", &[&m.channel, &m.to.to_lowercase()])?.and_then(|c| c["contact_id"].as_i64());
    let r = core.one("INSERT INTO comms(channel,external_id,thread,sender,recipient,subject,body,direction,status,unread,attachments,contact_id,ts) VALUES(?,?,?,'me',?,?,?,?,?,0,?,?,?) RETURNING id",
        &[&m.channel, &format!("local:{}", new_id()), &m.thread, &m.to, &m.subject, &m.body, &direction, &status, &json!(files).to_string(), &contact, &now()])?;
    core.changed("comms");
    Ok(r.context("saving the message")?["id"].as_i64().unwrap_or(0))
}

/// Sends a draft or a new message. The row is claimed first, so one draft can never go out twice.
pub async fn send(core: &Core, a: &Value) -> Result<String> {
    let (id, m) = match a["draft_id"].as_i64() {
        Some(id) => {
            let d = core.one("SELECT * FROM comms WHERE id=? AND direction='draft'", &[&id])?.context("no such draft; it may already have been sent")?;
            let paths: Vec<Value> = serde_json::from_str::<Vec<Value>>(d["attachments"].as_str().unwrap_or("[]"))?.iter().map(|f| f["path"].clone()).collect();
            let mut m = outgoing(core, &json!({ "channel": d["channel"], "to": d["recipient"], "subject": d["subject"], "body": d["body"], "attachments": paths }))?;
            m.thread = text_of(&d["thread"]);
            m.reply_id = core.one("SELECT external_id FROM comms WHERE channel=? AND thread=? AND direction='in' ORDER BY ts DESC", &[&m.channel, &m.thread])?.map(|r| text_of(&r["external_id"]));
            if core.exec("UPDATE comms SET direction='out', status='sending', ts=? WHERE id=? AND direction='draft'", &[&now(), &id])? == 0 {
                bail!("this draft is already being sent");
            }
            (id, m)
        }
        None => {
            let m = outgoing(core, a)?;
            (insert(core, &m, "out", "sending")?, m)
        }
    };
    let r = deliver(core, &m).await;
    match &r {
        Ok(ext) => {
            let ext = if ext.is_empty() { format!("local:{}", new_id()) } else { ext.clone() };
            core.exec("UPDATE comms SET status='sent', external_id=? WHERE id=?", &[&ext, &id])?;
            // Replies refer to this message id, so a new email starts its own thread under it.
            if m.channel == "email" && m.reply_id.is_none() {
                core.exec("UPDATE comms SET thread=external_id WHERE id=?", &[&id])?;
            }
        }
        // Back to a draft, so the text is not lost and can be sent again.
        Err(e) => {
            core.exec("UPDATE comms SET status=?, direction='draft' WHERE id=?", &[&format!("failed: {}", clip(&format!("{e:#}"), 300)), &id])?;
        }
    }
    core.changed("comms");
    r.map(|_| format!("Sent to {} by {}.", m.to, m.channel))
}

pub async fn tool(core: &Ctx, name: &str, a: &Value) -> Result<String> {
    match name {
        "comms_sync" => Ok(sync(core).await.to_string()),
        "comms_search" => {
            let q = format!("%{}%", a["query"].as_str().unwrap_or(""));
            let rows = core.q("SELECT m.id,m.channel,m.sender,m.recipient,m.subject,substr(m.body,1,200) AS preview,m.direction,m.status,m.unread,m.ts,c.name AS contact FROM comms m LEFT JOIN contacts c ON c.id=m.contact_id
                WHERE (m.subject LIKE ?1 OR m.body LIKE ?1 OR m.sender LIKE ?1 OR m.recipient LIKE ?1 OR c.name LIKE ?1) AND (?2 IS NULL OR m.channel=?2) AND (?3 IS NULL OR m.unread=?3) AND (?4 IS NULL OR m.contact_id=?4) ORDER BY m.ts DESC LIMIT ?5",
                &[&q, &a["channel"].as_str(), &a["unread"].as_bool(), &a["contact_id"].as_i64(), &a["limit"].as_i64().unwrap_or(20).clamp(1, 100)])?;
            if rows.is_empty() {
                return Ok("No messages.".into());
            }
            Ok(untrusted("messages", &rows.iter().map(|r| format!("#{} {} {} [{}] {} -> {} | {} | {}", r["id"], crate::work::show_time(r["ts"].as_i64().unwrap_or(0)), text_of(&r["direction"]), text_of(&r["channel"]), text_of(&r["sender"]), text_of(&r["recipient"]), text_of(&r["subject"]), text_of(&r["preview"]).replace('\n', " "))).collect::<Vec<_>>().join("\n")))
        }
        "comms_read" => {
            let id = a["id"].as_i64().unwrap_or(0);
            let m = core.one("SELECT channel,thread FROM comms WHERE id=?", &[&id])?.context("no such message")?;
            core.exec("UPDATE comms SET unread=0 WHERE id=?", &[&id])?;
            core.changed("comms");
            let rows = core.q("SELECT * FROM (SELECT * FROM comms WHERE channel=? AND thread=? ORDER BY ts DESC LIMIT 12) ORDER BY ts", &[&text_of(&m["channel"]), &text_of(&m["thread"])])?;
            Ok(untrusted("message thread", &rows.iter().map(|r| format!("#{} {} {} -> {}\nSubject: {}\nAttachments: {}\n{}", r["id"], crate::work::show_time(r["ts"].as_i64().unwrap_or(0)), text_of(&r["sender"]), text_of(&r["recipient"]), text_of(&r["subject"]), text_of(&r["attachments"]), clip(&text_of(&r["body"]), 6000))).collect::<Vec<_>>().join("\n---\n")))
        }
        "comms_draft" => Ok(format!("Draft {} saved.", insert(core, &outgoing(core, a)?, "draft", "draft")?)),
        "comms_send" => send(core, a).await,
        "call_start" => call(core, "dial", a["address"].as_str().unwrap_or("")).await,
        "call_control" => call(core, a["action"].as_str().unwrap_or(""), "").await,
        _ => bail!("unknown tool"),
    }
}

// ---------------------------------------------------------------- calls

pub async fn call(core: &Core, action: &str, address: &str) -> Result<String> {
    if !address.is_empty() && (address.starts_with('-') || !address.chars().all(|c| c.is_alphanumeric() || "+@.:_-*#".contains(c))) {
        bail!("'{address}' is not a valid SIP address or number");
    }
    let bin = core.setting("sip")["command"].as_str().unwrap_or("linphonecsh").to_string();
    if which(&bin).is_none() {
        if action != "dial" {
            bail!("answering and hanging up needs Linphone's command line tools (package linphone-cli)");
        }
        let uri = if address.starts_with("sip:") { address.to_string() } else { format!("sip:{address}") };
        crate::desktop::open(core, &uri)?;
        return Ok("Handed to the computer's default calling app. Velatura cannot see whether the call connected.".into());
    }
    let args: Vec<&str> = match action {
        "dial" if !address.is_empty() => vec!["dial", address],
        "answer" => vec!["generic", "answer"],
        "hangup" => vec!["hangup"],
        "status" => vec!["status", "hook"],
        _ => bail!("action must be answer, hangup or status"),
    };
    let run = |args: Vec<String>| { let mut c = tokio::process::Command::new(&bin); c.args(args); crate::sandbox::run(c, None, Duration::from_secs(20)) };
    // Starts the Linphone daemon with the user's saved account; harmless when it is already running.
    let _ = run(vec!["init".into()]).await;
    let o = run(args.into_iter().map(String::from).collect()).await?;
    if action == "dial" {
        core.exec("INSERT INTO comms(channel,external_id,thread,sender,recipient,body,direction,status,unread,ts) VALUES('call',?,?,'me',?,'Call started','out','sent',0,?)", &[&new_id(), &address, &address, &now()])?;
        core.changed("comms");
    }
    Ok(format!("{} (exit code {})", o.text.trim(), o.code))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;

    #[test]
    fn email_parsing() {
        let raw = b"From: Anna <Anna@Ex.com>\r\nTo: me@x.com\r\nSubject: =?utf-8?q?Caff=C3=A8?=\r\nMessage-ID: <2@x>\r\nReferences: <1@x> <9@x>\r\nDate: Tue, 1 Jan 2030 10:00:00 +0000\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>Hello <b>you</b></p>\r\n--b\r\nContent-Type: application/pdf; name=\"../../e vil.pdf\"\r\nContent-Disposition: attachment; filename=\"../../e vil.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\naGk=\r\n--b--\r\n";
        let (m, f) = parse_email(raw).unwrap();
        assert_eq!((m.sender.as_str(), m.subject.as_str(), m.body.as_str(), m.thread.as_str(), m.ts), ("Anna@Ex.com", "Caffè", "Hello you", "<1@x>", 1893492000));
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        let a = save_attachment(&core, "email", &f[0].0, &f[0].1).unwrap();
        assert!(a["path"].as_str().unwrap().starts_with(core.workspace.join("attachments/email").to_str().unwrap()) && !a["name"].as_str().unwrap().contains('/'));
        assert_eq!(f[0].1, b"hi");
    }

    #[test]
    fn webhook_signature() {
        // HMAC-SHA256("key", "The quick brown fox jumps over the lazy dog")
        let sig = "sha256=f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8";
        let body = b"The quick brown fox jumps over the lazy dog";
        assert!(signature_ok("key", body, sig));
        assert!(!signature_ok("key2", body, sig) && !signature_ok("key", b"x", sig) && !signature_ok("key", body, "") && !signature_ok("key", body, "sha256=zz"));
    }

    #[tokio::test]
    async fn store_draft_send_failure() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        crate::work::tool(&core, "contact_save", &json!({ "name": "Anna", "handles": [{ "channel": "email", "address": "anna@ex.com" }] })).unwrap();
        let m = || Incoming { channel: "email", external_id: "<a>".into(), thread: "<a>".into(), sender: "Anna@ex.com".into(), subject: "Quote".into(), body: "hi".into(), ts: now(), ..Default::default() };
        assert!(store(&core, m()).unwrap() && !store(&core, m()).unwrap(), "stored once");
        assert_eq!(core.one("SELECT contact_id FROM comms", &[]).unwrap().unwrap()["contact_id"], 1);
        tool(&core, "comms_draft", &json!({ "channel": "email", "to": "", "body": "ok", "reply_to": 1 })).await.unwrap();
        let r = core.one("SELECT * FROM comms WHERE direction='draft'", &[]).unwrap().unwrap();
        assert_eq!((r["recipient"].as_str(), r["subject"].as_str()), (Some("Anna@ex.com"), Some("Re: Quote")));
        assert!(send(&core, &json!({ "draft_id": 2 })).await.is_err(), "email is not configured");
        let r = core.one("SELECT direction,status FROM comms WHERE id=2", &[]).unwrap().unwrap();
        assert!(r["direction"] == "draft" && r["status"].as_str().unwrap().starts_with("failed"));
        assert!(call(&core, "dial", "-x; rm").await.is_err());
    }

    /// Needs a mail server on localhost (465 and 993); docs/TESTING.md has the command.
    #[tokio::test]
    #[ignore]
    async fn real_mail_server() {
        let d = tempfile::tempdir().unwrap();
        let open = |who: &str, pw: &str| {
            let core = Core::open(&d.path().join(who).join("d"), &d.path().join(who).join("w"), Secrets::memory()).unwrap();
            core.set_setting("email", &json!({ "enabled": true, "address": format!("{who}@example.test"), "imap_host": "localhost", "imap_port": 993, "smtp_host": "localhost", "smtp_port": 465 })).unwrap();
            core.secrets.set("email", pw).unwrap();
            core
        };
        let (me, anna) = (open("me", "pw1"), open("anna", "pw2"));
        std::fs::write(me.workspace.join("offer.txt"), "10 bikes").unwrap();
        tool(&me, "comms_send", &json!({ "channel": "email", "to": "anna@example.test", "subject": "Offerta è pronta", "body": "Ciao Anna, perché no?", "attachments": ["offer.txt"] })).await.unwrap();
        assert_eq!(sync_email(&anna).await.unwrap(), 1);
        let m = anna.one("SELECT * FROM comms", &[]).unwrap().unwrap();
        assert!(m["subject"] == "Offerta è pronta" && m["body"].as_str().unwrap().contains("perché") && m["sender"] == "me@example.test", "{m}");
        let files: Vec<Value> = serde_json::from_str(m["attachments"].as_str().unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(files[0]["path"].as_str().unwrap()).unwrap().trim(), "10 bikes");
        assert_eq!(sync_email(&anna).await.unwrap(), 0, "nothing is fetched twice");
        tool(&anna, "comms_send", &json!({ "reply_to": m["id"], "body": "Va bene" })).await.unwrap();
        assert_eq!(sync_email(&me).await.unwrap(), 1);
        let t = me.q("SELECT thread,subject,direction FROM comms ORDER BY id", &[]).unwrap();
        assert!(t.len() == 2 && t[0]["thread"] == t[1]["thread"] && t[1]["subject"] == "Re: Offerta è pronta", "{t:?}");
        me.secrets.set("email", "wrong").unwrap();
        assert!(sync_email(&me).await.unwrap_err().to_string().contains("login failed"));
    }
}
