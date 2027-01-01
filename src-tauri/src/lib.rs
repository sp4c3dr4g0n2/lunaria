pub mod agent;
pub mod api;
pub mod apps;
pub mod artcraft;
pub mod audio;
pub mod automations;
pub mod blackbox;
pub mod business;
pub mod comms;
pub mod core;
pub mod dashboards;
pub mod desktop;
pub mod files;
pub mod keys;
pub mod line;
pub mod live;
pub mod browser;
pub mod mcp;
pub mod office;
pub mod phone;
pub mod plugins;
pub mod policy;
pub mod providers;
pub mod rag;
pub mod sandbox;
pub mod secrets;
pub mod selfdev;
pub mod telegram;
pub mod tools;
pub mod web;
pub mod whatsapp;
pub mod work;
pub mod remote;
#[cfg(target_os = "linux")]
pub mod studio;

use serde_json::Value;
use tauri::{menu::{Menu, MenuItem}, tray::TrayIconBuilder, Emitter, Manager};

/// Loops that run while the app is open, also when its window is closed to the tray.
pub fn background(core: &core::Ctx) {
    tokio::spawn(automations::scheduler(core.clone()));
    tokio::spawn(comms::poller(core.clone()));
    tokio::spawn(telegram::serve(core.clone()));
    tokio::spawn(remote::serve(core.clone()));
    #[cfg(target_os = "linux")]
    tokio::spawn(studio::serve(core.clone()));
    tokio::spawn(office::watch(core.clone()));
    tokio::spawn(phone::serve(core.clone()));
    tokio::spawn(whatsapp::serve(core.clone()));
    let c = core.clone();
    tokio::spawn(async move { mcp::connect_all(&c).await });
    let c = core.clone();
    tokio::spawn(async move { let _ = providers::refresh(&c).await; providers::prove(&c).await; });
}

#[tauri::command]
async fn call(core: tauri::State<'_, core::Ctx>, cmd: String, args: Value) -> Result<Value, String> {
    api::dispatch(&core, &cmd, args).await.map_err(|e| format!("{e:#}"))
}

fn show(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![call])
        .setup(|app| {
            let data = app.path().app_data_dir()?;
            let documents = app.path().document_dir().or_else(|_| app.path().home_dir())?;
            // The app was called Velatura before. Its folders, database and keyring entries keep that name, so nothing is lost.
            let workspace = Some(documents.join("Velatura")).filter(|p| p.exists()).unwrap_or_else(|| documents.join("Lunaria"));
            let core = core::Core::open(&data, &workspace, secrets::Secrets::keyring())?;
            automations::seed(&core)?;
            plugins::seed(&core)?;
            let assets = app.asset_resolver();
            core.remote.assets(move |path| assets.get(path.into()).map(|a| (a.bytes, a.mime_type)));
            app.manage(core.clone());

            let it = core.setting("language") == "it";
            let item = |id: &str, text: &str| MenuItem::with_id(app, id, text, true, None::<&str>);
            let menu = Menu::with_items(app, &[&item("open", if it { "Apri Lunaria" } else { "Open Lunaria" })?, &item("mic", if it { "Spegni il microfono e cancella l'audio" } else { "Turn microphone off and clear audio" })?, &item("quit", if it { "Esci" } else { "Quit" })?])?;
            let icon = app.default_window_icon().ok_or("no icon")?;
            let icon = tauri::image::Image::new_owned(icon.rgba().to_vec(), icon.width(), icon.height());
            let c = core.clone();
            let tray = TrayIconBuilder::new().icon(icon.clone()).tooltip("Lunaria").menu(&menu).on_menu_event(move |app, e| match e.id.as_ref() {
                "open" => show(app),
                "mic" => { live::stop(&c); blackbox::stop(&c); }
                _ => app.exit(0),
            }).build(app)?;

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                background(&core);
                let mut rx = core.events.subscribe();
                let mut open = false;
                loop {
                    let ev = match rx.recv().await {
                        Ok(ev) => ev,
                        // The interface reloads its state when events were missed.
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => serde_json::json!({ "kind": "lagged", "data": null }),
                        Err(_) => break,
                    };
                    if ev["kind"] == "notify" {
                        use tauri_plugin_notification::NotificationExt;
                        let _ = handle.notification().builder().title(ev["data"]["title"].as_str().unwrap_or("")).body(ev["data"]["body"].as_str().unwrap_or("")).show();
                    }
                    if ev["kind"] == "restart" {
                        // The launcher picks the newest version; a plain restart would start this one again.
                        match std::env::var_os("LUNARIA_LAUNCHER") {
                            Some(l) => { let _ = std::process::Command::new("sh").args(["-c", "sleep 2; exec \"$0\""]).arg(l).spawn(); handle.exit(0); }
                            None => handle.restart(),
                        }
                    }
                    if ev["kind"] == "blackbox" && open != (ev["data"]["microphone_open"] == true) {
                        open = !open;
                        // The tray shows an open microphone even when the window is closed.
                        let _ = tray.set_icon(Some(if open { marked(&icon) } else { icon.clone() }));
                        let _ = tray.set_tooltip(Some(if open { "Lunaria - microphone on" } else { "Lunaria" }));
                        let _ = tray.set_title(open.then_some("● REC"));
                    }
                    let _ = handle.emit("core", ev);
                }
            });
            Ok(())
        })
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                // Automations and messages keep working in the tray unless the user turned that off.
                if w.state::<core::Ctx>().setting("background") != false {
                    api.prevent_close();
                    let _ = w.hide();
                }
            }
        })
        .build(tauri::generate_context!());
    match app {
        Ok(app) => app.run(|_, e| if let tauri::RunEvent::Exit = e { remote::close() }),
        Err(e) => {
            eprintln!("Lunaria could not start: {e}");
            std::process::exit(1);
        }
    }
}

/// The icon with a red dot in its lower right corner.
fn marked(icon: &tauri::image::Image<'_>) -> tauri::image::Image<'static> {
    let (w, h) = (icon.width() as i64, icon.height() as i64);
    let mut px = icon.rgba().to_vec();
    let (r, cx, cy) = (w / 4, w - w / 4, h - h / 4);
    for y in 0..h {
        for x in 0..w {
            if (x - cx).pow(2) + (y - cy).pow(2) <= r * r {
                let i = ((y * w + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&[255, 45, 45, 255]);
            }
        }
    }
    tauri::image::Image::new_owned(px, w as u32, h as u32)
}
