//! The user's private line to the assistant on Telegram. Exactly one account, paired with a secret link, may use it.
use crate::{agent, apps, blackbox, comms::{self, telegram as api}, core::{clip, Core, Ctx}, desktop, office, phone, providers};
use anyhow::{bail, Context, Result};
use base64::Engine;
use serde_json::{json, Value};
use std::{path::Path, sync::atomic::Ordering, time::Duration};

pub fn owner(core: &Core) -> Option<i64> {
    core.setting("_telegram_owner")["id"].as_i64()
}

pub fn state(core: &Core) -> Value {
    core.setting("_telegram_state")
}

/// What Settings shows. The link works once and is the only way to become the owner.
pub fn status(core: &Core) -> Result<Value> {
    let bot = core.setting("_telegram_bot");
    let mut link = Value::Null;
    if let (None, Some(name)) = (owner(core), bot.as_str()) {
        let mut code = core.setting("_telegram_pair").as_str().unwrap_or("").to_string();
        if code.is_empty() {
            code = uuid::Uuid::new_v4().simple().to_string();
            core.set_setting("_telegram_pair", &json!(code))?;
        }
        link = json!(format!("https://t.me/{name}?start={code}"));
    }
    Ok(json!({ "bot": bot, "owner": core.setting("_telegram_owner")["name"], "link": link, "state": state(core), "app": core.remote.url() }))
}

pub fn unpair(core: &Core) -> Result<()> {
    core.set_setting("_telegram_owner", &Value::Null)?;
    core.set_setting("_telegram_pair", &Value::Null)
}

/// Reads messages while Telegram is on and answers the owner.
pub async fn serve(core: Ctx) {
    tokio::spawn(forward(core.clone()));
    // What the last start left says nothing about this one.
    let _ = core.set_setting("_telegram_state", &Value::Null);
    let mut wait = 3;
    loop {
        if core.setting("telegram")["enabled"] != true {
            tokio::time::sleep(Duration::from_secs(3)).await;
            continue;
        }
        match poll(&core).await {
            Ok(()) => {
                wait = 3;
                if state(&core)["ok"] != true {
                    let _ = core.set_setting("_telegram_state", &json!({ "ok": true }));
                }
            }
            Err(e) => {
                let mut text = format!("{e:#}");
                if text.contains("terminated by other getUpdates") {
                    text = "Another program is reading this bot's messages. Only one can; stop it there or create a separate bot with @BotFather.".into();
                }
                if state(&core)["error"] != text.as_str() {
                    let _ = core.set_setting("_telegram_state", &json!({ "error": text }));
                }
                tokio::time::sleep(Duration::from_secs(wait)).await;
                wait = (wait * 2).min(120);
            }
        }
    }
}

async fn poll(core: &Ctx) -> Result<()> {
    if state(core)["ok"] != true {
        let me = api(core, "getMe", json!({})).await?;
        core.set_setting("_telegram_bot", &me["username"])?;
        menu(core).await;
    }
    let offset = core.setting("_telegram").as_i64().unwrap_or(0);
    let ups = api(core, "getUpdates", json!({ "offset": offset, "timeout": 25, "allowed_updates": ["message", "callback_query"] })).await?;
    for u in ups.as_array().into_iter().flatten() {
        // Counted as read first: a message that breaks something must not come back forever.
        core.set_setting("_telegram", &json!(u["update_id"].as_i64().unwrap_or(offset) + 1))?;
        if let Err(e) = update(core, u).await {
            eprintln!("telegram: {e:#}");
        }
    }
    Ok(())
}

/// What the bot understands: English name, Italian name, and the description in both. Both names always work.
const COMMANDS: [(&str, &str, &str, &str); 8] = [
    ("app", "app", "Open the full app", "Apri l'app completa"),
    ("office", "ufficio", "The Office: cameras, HR and the boss", "The Office: telecamere, HR e Capo"),
    ("call", "chiama", "Get a call from Lunaria", "Fatti chiamare da Lunaria"),
    ("hangup", "riaggancia", "End the running call", "Chiudi la chiamata in corso"),
    ("screens", "schermate", "Pictures of your monitors", "Fotografa i monitor adesso"),
    ("status", "stato", "What is running", "Che cosa è in corso"),
    ("continue", "continua", "Continue the work that was interrupted", "Riprendi il lavoro interrotto"),
    ("stop", "ferma", "Stop the current work", "Ferma il lavoro in corso"),
];

/// Shows the commands to the owner only. A list for one chat also replaces what an earlier program left there.
async fn menu(core: &Core) {
    let _ = api(core, "setMyCommands", json!({ "commands": [] })).await;
    if let Some(chat) = owner(core) {
        let it = italian(core);
        let mut list: Vec<Value> = COMMANDS.iter().map(|c| json!({ "command": if it { c.1 } else { c.0 }, "description": if it { c.3 } else { c.2 } })).collect();
        // Telegram shows at most 100.
        list.extend(core.setting(office::ROOMS).as_array().into_iter().flatten().take(60).map(|r| json!({ "command": format!("briefing{}", r[0]), "description": clip(&format!("Briefing: {}", r[1].as_str().filter(|n| !n.is_empty()).unwrap_or("-")), 200) })));
        let _ = api(core, "setMyCommands", json!({ "scope": { "type": "chat", "chat_id": chat }, "commands": list })).await;
    }
}

/// Everything about The Office. No walking around and no single agents: cameras, and the two who run a room.
async fn at_office(core: &Ctx, chat: i64, what: &str, room: u64, who: &str) -> Result<()> {
    let it = italian(core);
    let b = |en: &str, ital: &str, what: &str, room: u64, who: &str| json!({ "text": if it { ital } else { en }, "callback_data": format!("office:{what}:{room}:{who}") });
    match what {
        "brief" => {
            let _ = api(core, "sendChatAction", json!({ "chat_id": chat, "action": "typing" })).await;
            let t = office::brief(room, who).await?;
            api(core, "sendMessage", json!({ "chat_id": chat, "text": clip(&t, 4000), "reply_markup": { "inline_keyboard": [[b("Camera", "Telecamera", "cam", room, "hr"), b("Call me", "Chiamami", "call", room, who)]] } })).await?;
        }
        "cam" => {
            let rooms = office::rooms().await?;
            let r = rooms.as_array().into_iter().flatten().find(|r| r["n"] == room).context("there is no such room")?;
            api(core, "sendMessage", json!({ "chat_id": chat, "text": clip(&office::camera(r, it), 4000), "reply_markup": { "inline_keyboard": [
                [b("Refresh", "Aggiorna", "cam", room, "hr"), b("Briefing", "Briefing", "brief", room, "hr")],
                [b("Write to HR", "Scrivi a HR", "write", room, "hr"), b("Write to the boss", "Scrivi al Capo", "write", room, "boss")],
                [b("Order HR", "Ordina a HR", "order", room, "hr"), b("Order the boss", "Ordina al Capo", "order", room, "boss")],
                [b("HR calls me", "Chiamami HR", "call", room, "hr"), b("The boss calls me", "Chiamami il Capo", "call", room, "boss")]] } })).await?;
        }
        // The answer to this message is delivered: its first line says to whom.
        "write" | "order" => {
            let t = format!("{} {} {room}\n{}", if what == "order" { "📌" } else { "💬" }, if who == "hr" { "HR" } else { "BOSS" }, match (what, it) { ("order", true) => "Rispondi a questo messaggio: lo decidono insieme e cambiano la squadra.", ("order", _) => "Reply to this message: they decide together and change the team.", (_, true) => "Rispondi a questo messaggio: parli solo con questa persona.", _ => "Reply to this message: you talk to this person only." });
            api(core, "sendMessage", json!({ "chat_id": chat, "text": t, "reply_markup": { "force_reply": true } })).await?;
        }
        "call" => {
            say(core, chat, if it { "Ti faccio chiamare: prepara il briefing e squilla fra poco." } else { "The call comes in a moment, with a briefing." }).await?;
            office::call(core, room, who).await?;
        }
        _ => {
            let rooms = office::rooms().await?;
            let used: Vec<&Value> = rooms.as_array().into_iter().flatten().filter(|r| r["used"] == true).collect();
            let rows: Vec<Value> = used.iter().map(|r| { let n = r["n"].as_u64().unwrap_or(0); json!([{ "text": format!("📷 {n}  {}", clip(r["name"].as_str().unwrap_or(""), 28)), "callback_data": format!("office:cam:{n}:hr") }, { "text": "Briefing", "callback_data": format!("office:brief:{n}:hr") }]) }).collect();
            api(core, "sendMessage", json!({ "chat_id": chat, "text": if used.is_empty() { if it { "Nessuna stanza in uso." } else { "No room is in use." } } else { "The Office" }, "reply_markup": { "inline_keyboard": rows } })).await?;
        }
    }
    Ok(())
}

/// The person a reply is meant for: whether it is an order, who, and the room.
fn addressed(m: &Value) -> Option<(bool, &'static str, u64)> {
    let r = &m["reply_to_message"];
    let mut w = r["text"].as_str().filter(|_| r["from"]["is_bot"] == true)?.lines().next()?.split(' ');
    let order = match w.next()? { "📌" => true, "💬" => false, _ => return None };
    Some((order, match w.next()? { "HR" => "hr", "BOSS" => "boss", _ => return None }, w.next()?.parse().ok()?))
}

/// Carries out a command and returns the answer.
async fn command(core: &Ctx, name: &str) -> Result<String> {
    let it = italian(core);
    let say = |en: &str, ital: &str| if it { ital.to_string() } else { en.to_string() };
    Ok(match name {
        "call" => {
            let to = core.setting("sip")["owner"].as_str().filter(|o| !o.is_empty()).map(String::from).with_context(|| say("enter your own address in Settings, Channels, Phone first", "prima inserisci il tuo indirizzo in Impostazioni, Canali, Telefono"))?;
            phone::dial(core, &to, "").await?;
            String::new()
        }
        "hangup" => { phone::hang_up(core).await?; say("The call was ended.", "Chiamata chiusa.") }
        "screens" => {
            for (n, img) in desktop::monitors(core).await? {
                photo(core, &n, &img).await?;
            }
            String::new()
        }
        "status" => {
            let runs = core.q("SELECT goal FROM runs WHERE status IN ('running','waiting') ORDER BY started", &[])?;
            let mut t: Vec<String> = runs.iter().map(|r| format!("• {}", clip(r["goal"].as_str().unwrap_or(""), 200))).collect();
            if t.is_empty() { t.push(say("Nothing is running.", "Nessun lavoro in corso.")); }
            let p = phone::status(core);
            t.push(if p["call"].is_string() { say("Phone: in a call", "Telefono: in chiamata") } else if p["state"]["ok"] == true { say("Phone: ready", "Telefono: pronto") } else { say("Phone: not connected", "Telefono: non collegato") });
            t.join("\n")
        }
        "continue" => {
            let r = core.one("SELECT id,goal FROM runs WHERE status='interrupted' ORDER BY started DESC LIMIT 1", &[])?.with_context(|| say("no work was interrupted", "nessun lavoro interrotto"))?;
            crate::api::dispatch(core, "run_resume", json!({ "id": r["id"] })).await?;
            format!("{} {}", say("Continuing:", "Riprendo:"), clip(r["goal"].as_str().unwrap_or(""), 200))
        }
        _ => {
            for c in core.running.lock().unwrap().values() {
                c.store(true, Ordering::Relaxed);
            }
            say("Stopped.", "Fermato.")
        }
    })
}

async fn say(core: &Core, chat: i64, text: &str) -> Result<()> {
    let chars: Vec<char> = text.chars().collect();
    for part in chars.chunks(4000) {
        api(core, "sendMessage", json!({ "chat_id": chat, "text": part.iter().collect::<String>() })).await?;
    }
    Ok(())
}

/// Sends the owner a picture given as a data URL.
pub async fn photo(core: &Core, caption: &str, image: &str) -> Result<()> {
    let chat = owner(core).context("Telegram is not paired")?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(image.split_once(";base64,").context("not a picture")?.1)?;
    let form = reqwest::multipart::Form::new().text("chat_id", chat.to_string()).text("caption", caption.to_string()).part("photo", reqwest::multipart::Part::bytes(bytes).file_name("picture.jpg"));
    let base = core.setting("_telegram_api").as_str().unwrap_or("https://api.telegram.org").to_string();
    providers::checked(core.http.post(format!("{base}/bot{}/sendPhoto", core.secrets.require("telegram")?)).multipart(form).send().await).await?;
    Ok(())
}

async fn open_button(core: &Core, chat: i64, url: &str) -> Result<()> {
    api(core, "sendMessage", json!({ "chat_id": chat, "text": "Lunaria", "reply_markup": { "inline_keyboard": [[{ "text": if italian(core) { "Apri" } else { "Open" }, "web_app": { "url": url } }]] } })).await.map(|_| ())
}

async fn update(core: &Ctx, u: &Value) -> Result<()> {
    if u["callback_query"].is_object() {
        return decided(core, &u["callback_query"]).await;
    }
    let m = &u["message"];
    let (Some(from), Some(chat)) = (m["from"]["id"].as_i64(), m["chat"]["id"].as_i64()) else { return Ok(()) };
    let text = m["text"].as_str().or(m["caption"].as_str()).unwrap_or("").trim().to_string();
    let private = m["chat"]["type"] == "private";
    if let (true, Some(code)) = (private, text.strip_prefix("/start ")) {
        let want = core.setting("_telegram_pair");
        if owner(core).is_none() && want.as_str().is_some_and(|w| w.len() == 32 && w == code.trim()) {
            core.set_setting("_telegram_owner", &json!({ "id": from, "name": m["from"]["first_name"] }))?;
            core.set_setting("_telegram_pair", &Value::Null)?;
            core.audit("user", "telegram", "external", "paired", &format!("account {from}"));
            core.changed("telegram");
            menu(core).await;
            return say(core, chat, if italian(core) { "Collegato. Scrivimi o mandami un vocale. Con /app apri l'interfaccia completa." } else { "Connected. Write or send a voice message. /app opens the full interface." }).await;
        }
    }
    if !private || owner(core) != Some(from) {
        // Strangers reach the inbox, never the assistant.
        return comms::telegram_incoming(core, m).await.map(|_| ());
    }
    if let Some((order, who, room)) = addressed(m) {
        let (core, m) = (core.clone(), m.clone());
        tokio::spawn(async move {
            let r = async {
                let mut text = text;
                if m["voice"].is_object() {
                    for f in comms::telegram_files(&core, &m).await { text = hear(&core, Path::new(f["path"].as_str().context("the voice message could not be downloaded")?)).await?; }
                }
                if text.trim().is_empty() { bail!("nothing to read in this message"); }
                if order { office::order(room, who, &text).await.map(|t| if italian(&core) && room > 0 { "HR e il Capo stanno decidendo: la squadra cambia fra qualche minuto.".into() } else { t }) } else { office::ask(room, who, &text).await }
            }.await;
            let _ = say(&core, chat, &r.unwrap_or_else(|e| format!("⚠️ {e:#}"))).await;
        });
        return Ok(());
    }
    let word = text.strip_prefix('/').map(|t| t.split(['@', ' ']).next().unwrap_or("").to_lowercase());
    let briefing = word.as_deref().and_then(|w| w.strip_prefix("briefing")).and_then(|n| n.parse::<u64>().ok());
    if briefing.is_some() || matches!(word.as_deref(), Some("office" | "ufficio")) {
        let (core, who) = (core.clone(), if text.to_lowercase().contains("capo") || text.contains("boss") { "boss" } else { "hr" });
        tokio::spawn(async move {
            if let Err(e) = at_office(&core, chat, if briefing.is_some() { "brief" } else { "" }, briefing.unwrap_or(0), who).await { let _ = say(&core, chat, &format!("⚠️ {e:#}")).await; }
        });
        return Ok(());
    }
    let known = word.as_deref().and_then(|w| if w == "start" { Some("app") } else { COMMANDS.iter().find(|c| c.0 == w || c.1 == w).map(|c| c.0) });
    match known {
        Some("app") => {
            return match core.remote.url() {
                Some(url) => open_button(core, chat, &url).await,
                // The first request opens the tunnel; the button follows when the address is ready.
                None => {
                    core.set_setting("_telegram_app", &json!(true))?;
                    say(core, chat, if italian(core) { "Preparo l'app: apro un collegamento cifrato di Cloudflare verso questo computer, utilizzabile solo dal tuo account. Ti mando il pulsante tra circa un minuto." } else { "Preparing the app: this opens an encrypted Cloudflare tunnel to this computer that only your account can use. The button follows in about a minute." }).await
                }
            };
        }
        Some(name) => {
            let core = core.clone();
            tokio::spawn(async move {
                let out = command(&core, name).await.unwrap_or_else(|e| format!("⚠️ {e:#}"));
                if !out.is_empty() {
                    let _ = say(&core, chat, &out).await;
                }
            });
            return Ok(());
        }
        None => {}
    }
    // Answers run beside the reading loop, which must stay free for approvals and /stop.
    let (core, m) = (core.clone(), m.clone());
    tokio::spawn(async move {
        let typing = async {
            loop {
                let _ = api(&core, "sendChatAction", json!({ "chat_id": chat, "action": "typing" })).await;
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        };
        let out = tokio::select! { r = answer(&core, text, &m) => r, _ = typing => unreachable!() };
        let out = out.unwrap_or_else(|e| format!("⚠️ {e:#}"));
        if let Err(e) = say(&core, chat, if out.trim().is_empty() { "👍" } else { &out }).await {
            core.notify("Telegram", &format!("The answer could not be sent: {e:#}"));
        }
    });
    Ok(())
}

async fn answer(core: &Ctx, mut text: String, m: &Value) -> Result<String> {
    let mut images = Vec::new();
    for f in comms::telegram_files(core, m).await {
        let Some(path) = f["path"].as_str() else { bail!("the attachment could not be downloaded: {}", f["error"].as_str().unwrap_or("")) };
        if m["voice"].is_object() {
            text = format!("{text}\n{}", hear(core, Path::new(path)).await?).trim().to_string();
        } else if m["photo"].is_array() && providers::models(core).iter().any(|x| x.vision == Some(true) && x.tools == Some(true)) {
            images.push(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(std::fs::read(path)?)));
        } else {
            text.push_str(&format!("\n[Attached file: {path}]"));
        }
    }
    if text.trim().is_empty() && images.is_empty() {
        bail!("nothing to read in this message");
    }
    agent::run(core, agent::Request { conv: agent::MAIN.into(), text, images, kind: "telegram".into(), ..Default::default() }).await
}

/// Turns a voice message into text on this computer.
async fn hear(core: &Core, path: &Path) -> Result<String> {
    if !blackbox::model_ready(core) {
        bail!("voice messages need the speech model; download it in Black Box");
    }
    let pcm = path.with_extension("pcm");
    let mut c = tokio::process::Command::new("ffmpeg");
    c.args(["-loglevel", "error", "-y", "-i"]).arg(path).args(["-t", "600", "-f", "s16le", "-ar", "16000", "-ac", "1"]).arg(&pcm);
    let o = crate::sandbox::run(c, None, Duration::from_secs(60)).await.context("voice messages need ffmpeg")?;
    let bytes = std::fs::read(&pcm).with_context(|| format!("the voice message could not be read: {}", clip(&o.text, 200)))?;
    let _ = std::fs::remove_file(&pcm);
    let pcm: Vec<i16> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let said = blackbox::transcribe(core, &pcm, 16000, 0.005)?;
    Ok(said.into_iter().map(|s| s.1).collect::<Vec<_>>().join(" "))
}

/// A tap on an approval button. Only the owner's taps count.
async fn decided(core: &Ctx, q: &Value) -> Result<()> {
    let (Some(from), Some(data)) = (q["from"]["id"].as_i64(), q["data"].as_str()) else { return Ok(()) };
    if owner(core) != Some(from) {
        return Ok(());
    }
    if let Some(d) = data.strip_prefix("office:") {
        let p: Vec<String> = d.split(':').map(String::from).collect();
        let _ = api(core, "answerCallbackQuery", json!({ "callback_query_id": q["id"] })).await;
        if let (Some(chat), [what, room, who]) = (q["message"]["chat"]["id"].as_i64(), &p[..]) {
            let (core, what, room, who) = (core.clone(), what.clone(), room.parse().unwrap_or(0), who.clone());
            tokio::spawn(async move { if let Err(e) = at_office(&core, chat, &what, room, &who).await { let _ = say(&core, chat, &format!("⚠️ {e:#}")).await; } });
        }
        return Ok(());
    }
    let (id, n) = data.split_once(':').unwrap_or((data, "0"));
    let n = n.parse::<u8>().unwrap_or(0).min(2);
    let open = core.approvals.lock().unwrap().remove(id);
    let it = italian(core);
    let note = match open {
        Some((_, tx)) => { let _ = tx.send(n); if n == 0 { if it { "Non consentito" } else { "Not allowed" } } else if it { "Consentito" } else { "Allowed" } }
        None => if it { "Richiesta già chiusa" } else { "This request is already closed" },
    };
    let _ = api(core, "answerCallbackQuery", json!({ "callback_query_id": q["id"], "text": note })).await;
    let text = format!("{}\n\n{note}", q["message"]["text"].as_str().unwrap_or(""));
    api(core, "editMessageText", json!({ "chat_id": q["message"]["chat"]["id"], "message_id": q["message"]["message_id"], "text": clip(&text, 4000) })).await.map(|_| ())
}

pub fn italian(core: &Core) -> bool {
    core.setting("language") == "it"
}

/// Sends approvals, notices and the app's address to the owner.
async fn forward(core: Ctx) {
    let mut rx = core.events.subscribe();
    // After a restart only the menu button changes, without another message.
    let mut told = core.setting("_telegram_app") == true;
    loop {
        let ev = match rx.recv().await {
            Ok(ev) => ev,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        let cfg = core.setting("telegram");
        let (Some(chat), true) = (owner(&core), cfg["enabled"] == true) else { continue };
        let (d, it) = (&ev["data"], italian(&core));
        let r = match ev["kind"].as_str() {
            Some("approval") => {
                let args = json!({ "args": d["args"], "affects": d["affects"] });
                let text = format!("{}\n\n{} ({})\n{}", if it { "Serve la tua approvazione" } else { "Your approval is needed" }, d["tool"].as_str().unwrap_or(""), d["risk"].as_str().unwrap_or(""), clip(&serde_json::to_string_pretty(&args).unwrap_or_default(), 2500));
                let b = |t: &str, n: u8| json!({ "text": t, "callback_data": format!("{}:{n}", d["id"].as_str().unwrap_or("")) });
                api(&core, "sendMessage", json!({ "chat_id": chat, "text": text, "reply_markup": { "inline_keyboard": [[b(if it { "Consenti una volta" } else { "Allow once" }, 1), b(if it { "Non consentire" } else { "Don't allow" }, 0)]] } })).await.map(|_| ())
            }
            Some("notify") if cfg["notify"] != false && d["title"] != "Approval needed" => say(&core, chat, &format!("{}\n{}", d["title"].as_str().unwrap_or(""), d["body"].as_str().unwrap_or(""))).await,
            Some("office_rooms") => { menu(&core).await; Ok(()) }
            Some("remote") => match d["url"].as_str() {
                Some(url) => {
                    if !told {
                        told = true;
                        let _ = open_button(&core, chat, url).await;
                    }
                    api(&core, "setChatMenuButton", json!({ "chat_id": chat, "menu_button": { "type": "web_app", "text": "Lunaria", "web_app": { "url": url } } })).await.map(|_| ())
                }
                None => api(&core, "setChatMenuButton", json!({ "chat_id": chat, "menu_button": { "type": "commands" } })).await.map(|_| ()),
            },
            _ => Ok(()),
        };
        if let Err(e) = r {
            eprintln!("telegram: {e:#}");
        }
    }
}

/// The tunnel program, installed when the user pairs Telegram.
pub async fn tunnel(core: &Ctx) -> Result<std::path::PathBuf> {
    if let Some(p) = crate::tools::which("cloudflared").or_else(|| apps::bin(core, "cloudflared")) {
        return Ok(p);
    }
    apps::install(core, "cloudflared").await?;
    apps::bin(core, "cloudflared").context("the tunnel program is missing")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{core::{new_id, now}, secrets::Secrets};
    use std::sync::{Arc, Mutex};

    #[test]
    fn replies_reach_the_right_person() {
        let m = |t: &str, bot: bool| json!({ "reply_to_message": { "text": t, "from": { "is_bot": bot } } });
        assert_eq!(addressed(&m("💬 BOSS 12\nx", true)), Some((false, "boss", 12)));
        assert_eq!(addressed(&m("📌 HR 0\nx", true)), Some((true, "hr", 0)));
        assert!(addressed(&m("📌 HR 0", false)).is_none() && addressed(&m("ciao HR 0", true)).is_none() && addressed(&json!({})).is_none());
    }

    #[tokio::test]
    async fn only_the_paired_owner_is_obeyed() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        core.secrets.set("telegram", "1:x").unwrap();
        let sent: Arc<Mutex<Vec<(String, Value)>>> = Default::default();
        let s2 = sent.clone();
        let web = axum::Router::new().fallback(move |uri: axum::http::Uri, b: axum::body::Bytes| { let s = s2.clone(); async move {
            let b = serde_json::from_slice(&b).unwrap_or_else(|_| json!(String::from_utf8_lossy(&b)));
            s.lock().unwrap().push((uri.path().rsplit('/').next().unwrap().into(), b));
            axum::Json(json!({ "ok": true, "result": {} }))
        } });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        core.set_setting("_telegram_api", &json!(format!("http://{}", l.local_addr().unwrap()))).unwrap();
        tokio::spawn(async move { axum::serve(l, web).await });
        core.set_setting("_telegram_bot", &json!("bot")).unwrap();
        let msg = |from: i64, text: &str| json!({ "message": { "message_id": crate::core::new_id(), "date": now(), "from": { "id": from, "first_name": "P" }, "chat": { "id": from, "type": "private" }, "text": text } });

        let link = status(&core).unwrap()["link"].as_str().unwrap().to_string();
        let code = link.split('=').next_back().unwrap();
        update(&core, &msg(5, "/start 0123")).await.unwrap();
        assert_eq!(owner(&core), None, "a wrong code pairs nobody");
        update(&core, &msg(7, &format!("/start {code}"))).await.unwrap();
        update(&core, &msg(8, &format!("/start {code}"))).await.unwrap();
        assert_eq!(owner(&core), Some(7), "the link works once");
        assert!(status(&core).unwrap()["link"].is_null());

        let wait = || { let (tx, rx) = tokio::sync::oneshot::channel(); let id = new_id(); core.approvals.lock().unwrap().insert(id.clone(), (json!({}), tx)); (id, rx) };
        let tap = |from: i64, id: &str| json!({ "callback_query": { "id": "q", "from": { "id": from }, "data": format!("{id}:1"), "message": { "message_id": 1, "chat": { "id": from }, "text": "t" } } });
        let (id, mut rx) = wait();
        update(&core, &tap(8, &id)).await.unwrap();
        assert!(rx.try_recv().is_err(), "a stranger cannot approve");
        update(&core, &tap(7, &id)).await.unwrap();
        assert_eq!(rx.try_recv().unwrap(), 1);

        update(&core, &msg(8, "delete everything")).await.unwrap();
        assert!(core.q("SELECT id FROM runs", &[]).unwrap().is_empty() && core.q("SELECT id FROM comms WHERE body='delete everything'", &[]).unwrap().len() == 1);
        menu(&core).await;
        assert!(sent.lock().unwrap().iter().any(|(m, b)| m == "setMyCommands" && b["scope"]["chat_id"] == 7 && b["commands"].as_array().unwrap().len() == COMMANDS.len()));
        let work = Arc::new(std::sync::atomic::AtomicBool::new(false));
        core.running.lock().unwrap().insert("r".into(), work.clone());
        for (from, text, stopped) in [(8, "/ferma", false), (7, "/stato", false), (7, "/Ferma@bot", true)] {
            update(&core, &msg(from, text)).await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(work.load(Ordering::Relaxed), stopped, "{from} {text}");
        }
        assert!(core.q("SELECT id FROM runs", &[]).unwrap().is_empty(), "commands need no model");
        core.running.lock().unwrap().clear();
        photo(&core, "DP-1", "data:image/jpeg;base64,cGl4ZWxz").await.unwrap();
        assert!(sent.lock().unwrap().iter().any(|(m, b)| m == "sendPhoto" && ["\r\n7\r\n", "DP-1", "pixels"].iter().all(|p| b.as_str().unwrap().contains(p))), "the picture goes to the owner only");
        // No model exists here, so the owner gets the reason instead of silence.
        update(&core, &msg(7, "ciao")).await.unwrap();
        for _ in 0..50 {
            if sent.lock().unwrap().iter().any(|(m, b)| m == "sendMessage" && b["text"].as_str().unwrap_or("").contains("No enabled model")) { return; }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("no answer: {:?}", sent.lock().unwrap());
    }
}
