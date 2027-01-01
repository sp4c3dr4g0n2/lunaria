//! Screen, applications and input. Input goes through the desktop portal, so the system asks the user first.
use crate::{core::Core, files, tools::which};
use anyhow::{bail, Context, Result};
use base64::Engine;
use serde_json::Value;
use std::{path::Path, time::Duration};

async fn capture(dir: &Path) -> Result<std::path::PathBuf> {
    let png = dir.join("screen.png");
    let p = png.to_string_lossy().into_owned();
    // PowerShell ships with Windows and can copy the screen without another program.
    let ps = format!("Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; [System.Drawing.Graphics]::FromImage($i).CopyFromScreen($b.Location,[System.Drawing.Point]::Empty,$b.Size); $i.Save('{}')", p.replace('\'', "''"));
    let (bin, args): (&str, Vec<&str>) = if cfg!(target_os = "macos") { ("screencapture", vec!["-x", &p]) }
        else if cfg!(windows) { ("powershell", vec!["-NoProfile", "-NonInteractive", "-Command", &ps]) }
        else if which("spectacle").is_some() { ("spectacle", vec!["-b", "-n", "-f", "-o", &p]) }
        else if which("grim").is_some() { ("grim", vec![&p]) }
        else if which("gnome-screenshot").is_some() { ("gnome-screenshot", vec!["-f", &p]) }
        else { bail!("no screenshot program found (install spectacle or grim)") };
    let mut c = tokio::process::Command::new(bin);
    c.args(args);
    let o = crate::sandbox::run(c, None, Duration::from_secs(20)).await?;
    // Spectacle can return before the file is complete.
    for _ in 0..20 {
        if std::fs::metadata(&png).is_ok_and(|m| m.len() > 0) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if !std::fs::metadata(&png).is_ok_and(|m| m.len() > 0) {
        bail!("the screenshot failed: {}", o.text);
    }
    Ok(png)
}

/// Where each monitor sits on the KDE desktop, from left to right: name, x, y, width, height.
fn layout(kscreen: &str) -> Vec<(String, f64, f64, f64, f64)> {
    let v: Value = serde_json::from_str(kscreen).unwrap_or_default();
    let mut all: Vec<_> = v["outputs"].as_array().into_iter().flatten().filter(|o| o["enabled"] == true).filter_map(|o| {
        let (n, scale) = (|k: &str, f: &str| o[k][f].as_f64(), o["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0));
        Some((o["name"].as_str()?.to_string(), n("pos", "x")?, n("pos", "y")?, n("size", "width")? / scale, n("size", "height")? / scale))
    }).collect();
    all.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
    all
}

/// One picture per monitor for the user, as (name, data URL).
pub async fn monitors(core: &Core) -> Result<Vec<(String, String)>> {
    let dir = tempfile_dir(core)?;
    let out = async {
        let png = capture(&dir).await?;
        let found = match which("kscreen-doctor").filter(|_| which("ffmpeg").is_some()) {
            Some(k) => {
                let mut c = tokio::process::Command::new(k);
                c.arg("-j");
                crate::sandbox::run(c, None, Duration::from_secs(5)).await.map(|o| layout(o.text.split("\n[stderr]").next().unwrap_or(""))).unwrap_or_default()
            }
            // shortcut: one picture of the whole desktop, when other desktops than KDE matter
            None => vec![],
        };
        let data = |mime: &str, p: &Path| anyhow::Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(std::fs::read(p)?)));
        if found.is_empty() {
            return Ok(vec![("Desktop".to_string(), data("image/png", &png)?)]);
        }
        let (x0, y0) = found.iter().fold((f64::MAX, f64::MAX), |a, m| (a.0.min(m.1), a.1.min(m.2)));
        let (w, h) = found.iter().fold((0f64, 0f64), |a, m| (a.0.max(m.1 + m.3 - x0), a.1.max(m.2 + m.4 - y0)));
        let mut c = tokio::process::Command::new("ffmpeg");
        c.args(["-loglevel", "error", "-y", "-i"]).arg(&png);
        for (i, m) in found.iter().enumerate() {
            // Shares of the whole picture, so that scaled screens fit too.
            c.args(["-vf", &format!("crop=iw*{}:ih*{}:iw*{}:ih*{}", m.3 / w, m.4 / h, (m.1 - x0) / w, (m.2 - y0) / h), "-frames:v", "1", "-q:v", "3"]).arg(dir.join(format!("{i}.jpg")));
        }
        let o = crate::sandbox::run(c, None, Duration::from_secs(20)).await?;
        if o.code != 0 {
            bail!("cutting the screenshot failed: {}", o.text);
        }
        found.iter().enumerate().map(|(i, m)| Ok((m.0.clone(), data("image/jpeg", &dir.join(format!("{i}.jpg")))?))).collect()
    }.await;
    let _ = std::fs::remove_dir_all(&dir);
    out
}

pub async fn screenshot(core: &Core) -> Result<String> {
    let dir = tempfile_dir(core)?;
    let png = capture(&dir).await?;
    let mut image = ("image/png", png.clone());
    if which("ffmpeg").is_some() {
        let jpg = dir.join("screen.jpg");
        let mut c = tokio::process::Command::new("ffmpeg");
        c.args(["-loglevel", "error", "-y", "-i"]).arg(&png).args(["-vf", "scale='min(1568,iw)':-2", "-q:v", "4"]).arg(&jpg);
        if crate::sandbox::run(c, None, Duration::from_secs(20)).await.is_ok_and(|o| o.code == 0) {
            image = ("image/jpeg", jpg);
        }
    }
    let bytes = std::fs::read(&image.1).context("the screenshot failed");
    let _ = std::fs::remove_dir_all(&dir);
    Ok(format!("data:{};base64,{}", image.0, base64::engine::general_purpose::STANDARD.encode(bytes?)))
}

fn tempfile_dir(core: &Core) -> Result<std::path::PathBuf> {
    let d = core.data.join("staging").join(crate::core::new_id());
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

fn spawn(bin: &str, args: &[&str]) -> Result<()> {
    let mut child = std::process::Command::new(bin).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().with_context(|| format!("could not start {bin}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

pub fn open(core: &Core, target: &str) -> Result<String> {
    let opener = if cfg!(target_os = "macos") { "open" } else if cfg!(windows) { "explorer" } else { "xdg-open" };
    if ["https://", "http://", "sip:", "mailto:"].iter().any(|p| target.starts_with(p)) {
        spawn(opener, &[target])?;
    } else if cfg!(target_os = "linux") && !target.contains('/') && ["/usr/share/applications", "/var/lib/snapd/desktop/applications", "/usr/local/share/applications"].iter().map(|d| d.to_string())
        .chain(dirs::data_dir().map(|d| d.join("applications").to_string_lossy().into_owned())).any(|d| Path::new(&d).join(format!("{}.desktop", target.trim_end_matches(".desktop"))).exists()) {
        spawn("gtk-launch", &[target.trim_end_matches(".desktop")])?;
    } else {
        let p = files::resolve(core, target)?;
        if !p.exists() {
            bail!("{} does not exist and is not an installed application ID", p.display());
        }
        // Opening a program file would run it outside the sandbox.
        let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if ["desktop", "sh", "appimage", "exe", "bat", "cmd", "msi", "run", "jar", "py"].contains(&ext.as_str()) {
            bail!("refusing to open a program file; use shell instead");
        }
        spawn(opener, &[&p.to_string_lossy()])?;
    }
    Ok(format!("Opened {target}."))
}

fn keysym(name: &str) -> Option<i32> {
    Some(match name.to_lowercase().as_str() {
        "return" | "enter" => 0xff0d, "tab" => 0xff09, "escape" | "esc" => 0xff1b, "backspace" => 0xff08, "delete" => 0xffff,
        "left" => 0xff51, "up" => 0xff52, "right" => 0xff53, "down" => 0xff54, "home" => 0xff50, "end" => 0xff57, "pageup" => 0xff55, "pagedown" => 0xff56,
        "ctrl" | "control" => 0xffe3, "shift" => 0xffe1, "alt" => 0xffe9, "super" | "meta" => 0xffeb, "space" => 0x20,
        n if n.len() > 1 && n.starts_with('f') => 0xffbd + n[1..].parse::<i32>().ok().filter(|i| (1..=12).contains(i))?,
        n if n.chars().count() == 1 => char_sym(n.chars().next()?),
        _ => return None,
    })
}
fn char_sym(c: char) -> i32 {
    match c as u32 {
        0x0a => 0xff0d,
        0x09 => 0xff09,
        u @ (0x20..=0x7e | 0xa0..=0xff) => u as i32,
        u => 0x0100_0000 + u as i32,
    }
}

/// Positions run from 0 to 1000 across all screens together, like the screenshot the model saw.
fn place(a: &Value, area: (f64, f64, f64, f64)) -> Result<(f64, f64)> {
    let n = |k: &str| a[k].as_f64().filter(|v| (0.0..=1000.0).contains(v)).with_context(|| format!("{k} must be between 0 and 1000"));
    Ok((area.0 + n("x")? / 1000.0 * (area.2 - 1.0), area.1 + n("y")? / 1000.0 * (area.3 - 1.0)))
}

#[cfg(target_os = "linux")]
pub async fn input(core: &Core, actions: &[Value]) -> Result<String> {
    use ashpd::desktop::{remote_desktop::{Axis, DeviceType, KeyState::{Pressed, Released}, RemoteDesktop}, screencast::{CursorMode, Screencast, SourceType}, PersistMode};
    if actions.is_empty() || actions.len() > 100 {
        bail!("give between 1 and 100 actions");
    }
    let rd = RemoteDesktop::new().await.context("this desktop has no remote-control portal")?;
    let session = rd.create_session().await?;
    let saved = core.setting("_portal_token");
    rd.select_devices(&session, DeviceType::Keyboard | DeviceType::Pointer, saved.as_str(), PersistMode::ExplicitlyRevoked).await?;
    // Exact positions need to know the screens, which the portal shares only together with their picture. The picture is never opened.
    let screens = actions.iter().any(|a| matches!(a["type"].as_str(), Some("move_to" | "click_at" | "drag")));
    if screens {
        Screencast::new().await?.select_sources(&session, CursorMode::Hidden, SourceType::Monitor.into(), true, None, PersistMode::DoNot).await?;
    }
    let granted = rd.start(&session, None).await?.response().context("the system did not grant mouse and keyboard control")?;
    if let Some(t) = granted.restore_token() {
        core.set_setting("_portal_token", &Value::String(t.into()))?;
    }
    let streams: Vec<(u32, (f64, f64), (f64, f64))> = granted.streams().into_iter().flatten().filter_map(|s| {
        let ((x, y), (w, h)) = (s.position().unwrap_or((0, 0)), s.size()?);
        Some((s.pipe_wire_node_id(), (x as f64, y as f64), (w as f64, h as f64)))
    }).collect();
    if screens && streams.is_empty() {
        bail!("the system did not share a screen, so exact positions are not available; use move with dx and dy");
    }
    let (left, top) = (streams.iter().map(|s| s.1 .0).fold(f64::MAX, f64::min), streams.iter().map(|s| s.1 .1).fold(f64::MAX, f64::min));
    let (right, bottom) = (streams.iter().map(|s| s.1 .0 + s.2 .0).fold(0.0, f64::max), streams.iter().map(|s| s.1 .1 + s.2 .1).fold(0.0, f64::max));
    let to = |a: &Value| -> Result<(u32, f64, f64)> {
        let (x, y) = place(a, (left, top, right - left, bottom - top))?;
        streams.iter().find(|s| x >= s.1 .0 && x < s.1 .0 + s.2 .0 && y >= s.1 .1 && y < s.1 .1 + s.2 .1).map(|s| (s.0, x - s.1 .0, y - s.1 .1)).context("that position is on no shared screen")
    };
    // Linux input event codes.
    let button = |a: &Value| match a["button"].as_str().unwrap_or("left") { "right" => 0x111, "middle" => 0x112, _ => 0x110 };
    for a in actions {
        match a["type"].as_str().unwrap_or("") {
            "move" => rd.notify_pointer_motion(&session, a["dx"].as_f64().unwrap_or(0.0), a["dy"].as_f64().unwrap_or(0.0)).await?,
            "move_to" => {
                let (s, x, y) = to(a)?;
                rd.notify_pointer_motion_absolute(&session, s, x, y).await?;
            }
            "drag" => {
                let (s, x, y) = to(a)?;
                rd.notify_pointer_button(&session, button(a), Pressed).await?;
                tokio::time::sleep(Duration::from_millis(80)).await;
                rd.notify_pointer_motion_absolute(&session, s, x, y).await?;
                tokio::time::sleep(Duration::from_millis(80)).await;
                rd.notify_pointer_button(&session, button(a), Released).await?;
            }
            kind @ ("click" | "click_at") => {
                if kind == "click_at" {
                    let (s, x, y) = to(a)?;
                    rd.notify_pointer_motion_absolute(&session, s, x, y).await?;
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
                for _ in 0..a["times"].as_i64().unwrap_or(1).clamp(1, 3) {
                    rd.notify_pointer_button(&session, button(a), Pressed).await?;
                    rd.notify_pointer_button(&session, button(a), Released).await?;
                }
            }
            "scroll" => rd.notify_pointer_axis_discrete(&session, Axis::Vertical, a["steps"].as_i64().unwrap_or(1).clamp(-50, 50) as i32).await?,
            "text" => {
                for c in a["text"].as_str().unwrap_or("").chars().take(5000) {
                    rd.notify_keyboard_keysym(&session, char_sym(c), Pressed).await?;
                    rd.notify_keyboard_keysym(&session, char_sym(c), Released).await?;
                    tokio::time::sleep(Duration::from_millis(8)).await;
                }
            }
            "key" => {
                let combo = a["key"].as_str().unwrap_or("");
                let keys = combo.split('+').map(|k| keysym(k.trim()).with_context(|| format!("unknown key {k}"))).collect::<Result<Vec<_>>>()?;
                for k in &keys {
                    rd.notify_keyboard_keysym(&session, *k, Pressed).await?;
                }
                for k in keys.iter().rev() {
                    rd.notify_keyboard_keysym(&session, *k, Released).await?;
                }
            }
            "wait" => tokio::time::sleep(Duration::from_millis(a["ms"].as_u64().unwrap_or(200).min(5000))).await,
            x => bail!("unknown action {x}"),
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let _ = session.close().await;
    Ok("Done. Take a screenshot to check the result.".into())
}

#[cfg(not(target_os = "linux"))]
fn key_of(name: &str) -> Option<enigo::Key> {
    use enigo::Key::*;
    Some(match keysym(name)? {
        0xff0d => Return, 0xff09 => Tab, 0xff1b => Escape, 0xff08 => Backspace, 0xffff => Delete, 0xff51 => LeftArrow, 0xff52 => UpArrow, 0xff53 => RightArrow, 0xff54 => DownArrow,
        0xff50 => Home, 0xff57 => End, 0xff55 => PageUp, 0xff56 => PageDown, 0xffe3 => Control, 0xffe1 => Shift, 0xffe9 => Alt, 0xffeb => Meta,
        0xffbe => F1, 0xffbf => F2, 0xffc0 => F3, 0xffc1 => F4, 0xffc2 => F5, 0xffc3 => F6, 0xffc4 => F7, 0xffc5 => F8, 0xffc6 => F9, 0xffc7 => F10, 0xffc8 => F11, 0xffc9 => F12,
        0x20 => Space,
        _ => Unicode(name.chars().next()?),
    })
}

/// Windows and macOS let a program send input directly; macOS asks for the accessibility permission once.
#[cfg(not(target_os = "linux"))]
pub async fn input(_: &Core, actions: &[Value]) -> Result<String> {
    use enigo::{Axis, Button, Coordinate::{Abs, Rel}, Direction::{Click, Press, Release}, Enigo, Keyboard, Mouse, Settings};
    if actions.is_empty() || actions.len() > 100 {
        bail!("give between 1 and 100 actions");
    }
    let actions = actions.to_vec();
    tokio::task::spawn_blocking(move || {
        let mut e = Enigo::new(&Settings::default()).context("the system did not grant mouse and keyboard control")?;
        // shortcut: only the main screen is addressed, add the others when a user with several asks.
        let (w, h) = e.main_display()?;
        let pause = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
        for a in &actions {
            let b = match a["button"].as_str().unwrap_or("left") { "right" => Button::Right, "middle" => Button::Middle, _ => Button::Left };
            let to = || place(a, (0.0, 0.0, w as f64, h as f64)).map(|(x, y)| (x as i32, y as i32));
            match a["type"].as_str().unwrap_or("") {
                "move" => e.move_mouse(a["dx"].as_i64().unwrap_or(0) as i32, a["dy"].as_i64().unwrap_or(0) as i32, Rel)?,
                "move_to" => { let (x, y) = to()?; e.move_mouse(x, y, Abs)? }
                "drag" => { let (x, y) = to()?; e.button(b, Press)?; pause(80); e.move_mouse(x, y, Abs)?; pause(80); e.button(b, Release)? }
                kind @ ("click" | "click_at") => {
                    if kind == "click_at" { let (x, y) = to()?; e.move_mouse(x, y, Abs)?; pause(40); }
                    for _ in 0..a["times"].as_i64().unwrap_or(1).clamp(1, 3) { e.button(b, Click)?; }
                }
                "scroll" => e.scroll(a["steps"].as_i64().unwrap_or(1).clamp(-50, 50) as i32, Axis::Vertical)?,
                "text" => e.text(&a["text"].as_str().unwrap_or("").chars().take(5000).collect::<String>())?,
                "key" => {
                    let keys = a["key"].as_str().unwrap_or("").split('+').map(|k| key_of(k.trim()).with_context(|| format!("unknown key {k}"))).collect::<Result<Vec<_>>>()?;
                    for k in &keys { e.key(*k, Press)?; }
                    for k in keys.iter().rev() { e.key(*k, Release)?; }
                }
                "wait" => pause(a["ms"].as_u64().unwrap_or(200).min(5000)),
                x => bail!("unknown action {x}"),
            }
            pause(30);
        }
        Ok("Done. Take a screenshot to check the result.".into())
    }).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors_are_read_from_left_to_right() {
        let j = r#"{"outputs":[{"enabled":true,"name":"B","pos":{"x":1920,"y":0},"size":{"width":3840,"height":2160},"scale":2},{"enabled":false,"name":"C"},{"enabled":true,"name":"A","pos":{"x":0,"y":0},"size":{"width":1920,"height":1080},"scale":1}]}"#;
        assert_eq!(layout(j), [("A".to_string(), 0.0, 0.0, 1920.0, 1080.0), ("B".to_string(), 1920.0, 0.0, 1920.0, 1080.0)]);
        assert!(layout("").is_empty());
    }
    #[test]
    fn keys() {
        assert_eq!((keysym("Return"), keysym("F5"), keysym("a"), keysym("nope")), (Some(0xff0d), Some(0xffc2), Some(0x61), None));
        assert_eq!(place(&serde_json::json!({ "x": 500, "y": 1000 }), (-100.0, 0.0, 201.0, 101.0)).unwrap(), (0.0, 100.0));
        assert!(place(&serde_json::json!({ "x": 1400, "y": 0 }), (0.0, 0.0, 10.0, 10.0)).is_err(), "pixels are refused");
        assert_eq!((char_sym('è'), char_sym('€')), (0xe8, 0x0100_20ac));
    }
}
