//! The user's own WhatsApp account, connected as a linked device like WhatsApp Web. This is not an official interface:
//! WhatsApp may block accounts that use one, above all for bulk messages.
use crate::{comms::{self, Incoming}, core::{Core, Ctx}};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{path::Path, sync::{Arc, Mutex}, time::Duration};
use tokio::sync::Notify;
use whatsapp_rust::{download::{DownloadLimits, Downloadable, MediaType}, media, pair_code::PairCodeOptions, prelude::*};

#[derive(Default)]
pub struct Link {
    pub wake: Notify,
    client: Mutex<Option<Arc<Client>>>,
    /// What Settings shows: a code to scan, a code to type, the linked number or a problem.
    shown: Mutex<Value>,
}

pub fn status(core: &Core) -> Value {
    core.whatsapp.shown.lock().unwrap().clone()
}

fn show(core: &Core, v: Value) {
    *core.whatsapp.shown.lock().unwrap() = v;
    core.changed("whatsapp");
}

/// Keeps the account connected while WhatsApp is on.
pub async fn serve(core: Ctx) {
    loop {
        if core.setting("whatsapp")["enabled"] != true {
            show(&core, Value::Null);
            core.whatsapp.wake.notified().await;
            continue;
        }
        let r = run(&core).await;
        core.whatsapp.client.lock().unwrap().take();
        let pause = match r {
            Ok(()) => 1,
            Err(e) => { show(&core, json!({ "error": format!("{e:#}") })); 60 }
        };
        let _ = tokio::time::timeout(Duration::from_secs(pause), core.whatsapp.wake.notified()).await;
    }
}

async fn run(core: &Ctx) -> Result<()> {
    let store = SqliteStore::open(core.data.join("whatsapp.db").to_str().context("the data folder has an unusual name")?).await.map_err(|e| anyhow::anyhow!("opening the WhatsApp link: {e}"))?;
    let out = Arc::new(Notify::new());
    let (qr, on, gone, msg, left) = (core.clone(), core.clone(), core.clone(), core.clone(), out.clone());
    let bot = Bot::builder().with_backend(store).with_event_delivery(EventDelivery::Ordered { capacity: 256 }).skip_history_sync()
        .on_qr_code(move |code, _| { let core = qr.clone(); async move {
            let svg = qrcode::QrCode::new(code).map(|q| q.render::<qrcode::render::svg::Color>().min_dimensions(240, 240).build()).unwrap_or_default();
            let typed = status(&core)["code"].clone();
            show(&core, json!({ "qr": svg, "code": typed }));
        } })
        .on_connected(move |c| { let core = on.clone(); async move { show(&core, json!({ "ok": true, "number": c.pn().map(|p| p.user.to_string()) })); } })
        .on_logged_out(move |_| { let (core, left) = (gone.clone(), left.clone()); async move {
            core.notify("WhatsApp", "The link was removed on the phone.");
            left.notify_one();
        } })
        .on_message(move |m| { let core = msg.clone(); async move {
            if let Err(e) = receive(&core, m).await {
                eprintln!("whatsapp: {e:#}");
            }
        } })
        .build().await.map_err(|e| anyhow::anyhow!("starting WhatsApp: {e}"))?;
    let handle = bot.spawn();
    *core.whatsapp.client.lock().unwrap() = Some(handle.client());
    let unlinked = tokio::select! {
        _ = out.notified() => true,
        _ = async { loop {
            core.whatsapp.wake.notified().await;
            if core.setting("whatsapp")["enabled"] != true { break; }
        } } => false,
    };
    core.whatsapp.client.lock().unwrap().take();
    let _ = tokio::time::timeout(Duration::from_secs(10), handle.shutdown()).await;
    if unlinked {
        forget(core);
    }
    Ok(())
}

/// The keys of an ended link are useless and stop a new one.
fn forget(core: &Core) {
    for f in ["whatsapp.db", "whatsapp.db-wal", "whatsapp.db-shm"] {
        let _ = std::fs::remove_file(core.data.join(f));
    }
    let mut s = core.setting("whatsapp");
    s["enabled"] = json!(false);
    let _ = core.set_setting("whatsapp", &s);
    show(core, Value::Null);
}

fn client(core: &Core) -> Result<Arc<Client>> {
    core.whatsapp.client.lock().unwrap().clone().filter(|c| c.is_logged_in()).context("WhatsApp is not linked; the user can link it in Settings, Channels")
}

/// Links with a code typed on the phone, for when the screen cannot be scanned.
pub async fn pair(core: &Core, number: &str) -> Result<Value> {
    let phone_number: String = number.chars().filter(char::is_ascii_digit).collect();
    if phone_number.len() < 8 {
        bail!("enter the full number with its country code, for example +39 333 1234567");
    }
    let c = core.whatsapp.client.lock().unwrap().clone().context("turn WhatsApp on first")?;
    let code = c.pair_with_code(PairCodeOptions { phone_number, ..Default::default() }).await.map_err(|e| anyhow::anyhow!("WhatsApp gave no code: {e}"))?;
    let mut s = status(core);
    s["code"] = json!(code);
    show(core, s);
    Ok(json!(code))
}

pub async fn unlink(core: &Core) -> Result<()> {
    if let Ok(c) = client(core) {
        let _ = tokio::time::timeout(Duration::from_secs(15), c.logout()).await;
    }
    forget(core);
    core.whatsapp.wake.notify_one();
    Ok(())
}

async fn receive(core: &Ctx, m: MessageContext) -> Result<()> {
    let s = &m.info.source;
    // Phone numbers are what people know; WhatsApp increasingly sends internal numbers instead.
    let known = |j: &Jid, alt: &Option<Jid>| if j.is_lid() { alt.clone().unwrap_or_else(|| j.clone()) } else { j.clone() }.to_non_ad();
    let (sender, chat) = (known(&s.sender, &s.sender_alt), if s.is_group { s.chat.to_non_ad() } else if s.is_from_me { known(&s.chat, &s.recipient_alt) } else { known(&s.chat, &s.sender_alt) });
    let chat = chat.to_string();
    if m.info.is_status_stanza || chat.ends_with("@broadcast") || chat.ends_with("@newsletter") {
        return Ok(());
    }
    let b = m.message.get_base_message();
    let mut files = Vec::new();
    let all: [(Option<&dyn Downloadable>, String); 5] = [
        (b.image_message.as_option().map(|x| x as _), "photo.jpg".into()),
        (b.video_message.as_option().map(|x| x as _), "video.mp4".into()),
        (b.audio_message.as_option().map(|x| x as _), "voice.ogg".into()),
        (b.sticker_message.as_option().map(|x| x as _), "sticker.webp".into()),
        (b.document_message.as_option().map(|x| x as _), b.document_message.as_option().and_then(|d| d.file_name.clone()).unwrap_or_else(|| "document".into())),
    ];
    for (file, name) in all {
        let Some(file) = file else { continue };
        let max = comms::MAX_ATTACHMENT as u64;
        let got = match m.client.download(file, DownloadLimits::new(max + 1024, max)).await {
            Ok(bytes) => comms::save_attachment(core, "whatsapp", &name, &bytes),
            Err(e) => Err(anyhow::anyhow!("{e}")),
        };
        files.push(got.unwrap_or_else(|e| json!({ "name": name, "error": format!("{e:#}") })));
    }
    let body = m.message.text_content().or(m.message.get_caption()).unwrap_or("").to_string();
    // Reactions, receipts and other technical messages carry nothing to read.
    if body.is_empty() && files.is_empty() {
        return Ok(());
    }
    let name = m.info.push_name.to_string();
    comms::store(core, Incoming { channel: "whatsapp", external_id: m.info.id.to_string(), thread: chat.clone(), sender: if s.is_from_me { "me".into() } else { sender.user.to_string() },
        recipient: if s.is_from_me { chat.split('@').next().unwrap_or("").into() } else { "me".into() }, subject: if s.is_from_me { String::new() } else { name }, body, ts: m.info.timestamp.as_secs(), attachments: files })?;
    Ok(())
}

/// A chat is a full address, a phone number with its country code otherwise.
pub fn chat(to: &str) -> Result<String> {
    if to.contains('@') {
        return Ok(to.trim().to_string());
    }
    let n: String = to.chars().filter(char::is_ascii_digit).collect();
    let n = n.trim_start_matches("00");
    if n.len() < 8 || to.chars().any(char::is_alphabetic) {
        bail!("'{to}' is not a phone number with its country code, for example +39 333 1234567");
    }
    Ok(format!("{n}@s.whatsapp.net"))
}

/// Sends text and files, and returns the message ID.
pub async fn send(core: &Core, to: &str, body: &str, files: &[std::path::PathBuf], mime: fn(&Path) -> &'static str) -> Result<String> {
    let c = client(core)?;
    let to: Jid = chat(to)?.parse().map_err(|e| anyhow::anyhow!("the WhatsApp address is not valid: {e}"))?;
    if to.is_pn() {
        let known = c.contacts().is_on_whatsapp(&[to.clone()]).await.map_err(|e| anyhow::anyhow!("checking the number: {e}"))?;
        if known.first().is_some_and(|k| !k.is_registered) {
            bail!("the number {} is not on WhatsApp", to.user);
        }
    }
    let failed = |e: String| anyhow::anyhow!("WhatsApp did not accept the message: {e}");
    let mut id = String::new();
    if !body.trim().is_empty() {
        id = c.send_text(to.clone(), body).await.map_err(|e| failed(e.to_string()))?.message_id.to_string();
    }
    for f in files {
        let mimetype = mime(f);
        let picture = mimetype.starts_with("image/");
        let up = c.upload(std::fs::read(f)?, if picture { MediaType::Image } else { MediaType::Document }, Default::default()).await.map_err(|e| failed(e.to_string()))?;
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned());
        let m = if picture {
            let mut o = media::ImageOptions::default();
            o.mimetype = Some(mimetype.into());
            media::image_message(up, o)
        } else {
            let mut o = media::DocumentOptions::default();
            (o.mimetype, o.file_name) = (Some(mimetype.into()), name);
            media::document_message(up, o)
        };
        id = c.send_message(to.clone(), m).await.map_err(|e| failed(e.to_string()))?.message_id.to_string();
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers() {
        for n in ["+39 333 123 4567", "00393331234567", "393331234567@s.whatsapp.net"] {
            assert_eq!(super::chat(n).unwrap(), "393331234567@s.whatsapp.net");
        }
        assert_eq!(super::chat("120363@g.us").unwrap(), "120363@g.us");
        assert!(super::chat("Anna").is_err() && super::chat("12").is_err());
    }
}
