//! Optional programs Lunaria can install for itself: the ArtCraft suite, the Blood language and a tunnel for the Telegram app.
//! Files come from each project's GitHub releases, must match the digest GitHub publishes, and stay in Lunaria's own folder.
use crate::{browser, core::{Core, Ctx}, mcp, plugins};
use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{path::{Path, PathBuf}, time::Duration};

pub struct App {
    pub id: &'static str,
    repo: &'static str,
    pub about: &'static str,
}

const fn a(id: &'static str, repo: &'static str, about: &'static str) -> App {
    App { id, repo, about }
}

pub const APPS: &[App] = &[
    a("artcraft", "storytold/artcraft", "AI image and video studio (desktop app)"),
    a("photocraft", "storytold/photocraft", "Photo editing and compositing"),
    a("vectorcraft", "storytold/vectorcraft", "Vector illustration, logos and icons"),
    a("lightcraft", "storytold/lightcraft", "Photo development and light editing"),
    a("effectcraft", "storytold/effectcraft", "Motion graphics and visual effects"),
    a("filmcraft", "storytold/filmcraft", "Video editing"),
    a("soundcraft", "storytold/soundcraft", "Audio recording and editing"),
    a("loopcraft", "storytold/loopcraft", "Music production"),
    a("gridcraft", "storytold/gridcraft", "Spreadsheets"),
    a("wordcraft", "storytold/wordcraft", "Text documents"),
    a("deckcraft", "storytold/deckcraft", "Presentations"),
    a("designcraft", "storytold/designcraft", "Page layout for print and publishing"),
    a("figcraft", "storytold/figcraft", "Interface design"),
    a("cadcraft", "storytold/cadcraft", "Technical drawing"),
    a("materialcraft", "storytold/materialcraft", "3D materials"),
    a("texturecraft", "storytold/texturecraft", "Textures for 3D models"),
    a("anicraft", "storytold/anicraft", "Animation"),
    a("pdfcraft", "storytold/pdfcraft", "PDF editing"),
    a("fontcraft", "storytold/fontcraft", "Font design"),
    a("boxcraft", "storytold/boxcraft", "3D modelling"),
    a("stencilcraft", "storytold/stencilcraft", "Diagrams"),
    a("blood", "anomalyco/blood", "The Blood programming language, made for AI agents (pre-alpha)"),
    a("baku", "anomalyco/baku", "Blender for agents, without a window"),
    a("browser", "vercel-labs/agent-browser", "Lets the assistant use your own Firefox, with your sign-ins, in its own tabs. Businesses get a separate browser"),
    a("cloudflared", "cloudflare/cloudflared", "Secure tunnel that lets Telegram reach the app on this computer"),
];

fn app(id: &str) -> Result<&'static App> {
    APPS.iter().find(|x| x.id == id).with_context(|| format!("unknown app {id}"))
}

pub fn dir(core: &Core, id: &str) -> PathBuf {
    core.data.join("apps").join(id)
}

fn info(core: &Core, id: &str) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(dir(core, id).join("installed.json")).ok()?).ok()
}

/// The program to run for an installed app.
pub fn bin(core: &Core, id: &str) -> Option<PathBuf> {
    info(core, id)?["bin"].as_str().map(PathBuf::from).filter(|p| p.is_file())
}

pub fn list(core: &Core) -> Value {
    let live = core.mcp.status();
    APPS.iter().map(|x| {
        let i = info(core, x.id);
        json!({ "id": x.id, "about": x.about, "source": format!("https://github.com/{}", x.repo), "suite": if x.repo.starts_with("storytold/") { "ArtCraft" } else { "Tools" },
            "version": i.as_ref().map(|i| i["version"].clone()), "gui": i.as_ref().is_some_and(|i| i["gui"].is_string()), "agent": i.as_ref().is_some_and(|i| i["mcp"] == true), "connected": live.get(x.id).is_some() })
    }).collect()
}

/// Which release file fits this computer, best first.
fn rank(name: &str) -> Option<u8> {
    let n = name.to_lowercase();
    let arm = cfg!(target_arch = "aarch64");
    let arch = if arm { n.contains("arm64") || n.contains("aarch64") } else { n.contains("x86_64") || n.contains("x64") || n.contains("amd64") };
    if !arch || n.contains("symbols") || n.contains("fips") || n.contains("debug") {
        return None;
    }
    if cfg!(target_os = "linux") && n.contains("linux") {
        return if n.ends_with("-linux-amd64") || n.ends_with("-linux-x64") || n.ends_with("-linux-arm64") { Some(0) } else if n.ends_with(".deb") && crate::tools::which("dpkg-deb").is_some() { Some(1) } else if n.ends_with(".tar.zst") { Some(2) } else if n.ends_with(".tar.gz") { Some(3) } else { None };
    }
    if cfg!(windows) && n.ends_with("-win32-x64.exe") {
        return Some(0);
    }
    if cfg!(windows) && n.contains("windows") {
        return if n.ends_with("portable.zip") { Some(0) } else if n.ends_with(".zip") { Some(1) } else if n.ends_with("amd64.exe") { Some(1) } else { None };
    }
    None
}

async fn release(core: &Core, repo: &str) -> Result<(String, Value)> {
    let v: Value = crate::providers::checked(core.http.get(format!("https://api.github.com/repos/{repo}/releases?per_page=8")).timeout(Duration::from_secs(30)).send().await).await.context("GitHub")?.json().await?;
    let all: Vec<&Value> = v.as_array().into_iter().flatten().collect();
    // A stable release when it has a file for this system, otherwise the newest preview.
    for stable in [true, false] {
        for r in all.iter().filter(|r| !stable || r["prerelease"] != true) {
            let best = r["assets"].as_array().into_iter().flatten().filter_map(|x| Some((rank(x["name"].as_str()?)?, x))).min_by_key(|x| x.0);
            if let Some((_, x)) = best {
                return Ok((r["tag_name"].as_str().unwrap_or("").into(), x.clone()));
            }
        }
    }
    bail!("{repo} publishes no file for this system")
}

fn files(root: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() => files(&e.path(), out),
            Ok(t) if t.is_file() => out.push(e.path()),
            _ => {}
        }
    }
}

/// Unpacks and returns the program for agents and the one with a window.
async fn unpack(id: &str, file: &Path, to: &Path) -> Result<(PathBuf, Option<PathBuf>)> {
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
    let mut c = if name.ends_with(".deb") {
        let mut c = tokio::process::Command::new("dpkg-deb");
        c.arg("-x").arg(file).arg(to);
        c
    } else if name.ends_with(".zip") || name.contains(".tar.") {
        // Windows 10 and later include a tar that also reads zip files.
        let mut c = tokio::process::Command::new("tar");
        c.arg("-xf").arg(file).arg("-C").arg(to);
        c
    } else {
        let p = to.join(if cfg!(windows) { format!("{id}.exe") } else { id.to_string() });
        std::fs::copy(file, &p)?;
        runnable(&p)?;
        return Ok((p, None));
    };
    c.env("LC_ALL", "C");
    let o = crate::sandbox::run(c, None, Duration::from_secs(600)).await?;
    if o.code != 0 {
        bail!("unpacking failed: {}", crate::core::clip(&o.text, 500));
    }
    let mut all = Vec::new();
    files(to, &mut all);
    let ext = if cfg!(windows) { ".exe" } else { "" };
    // Small files with these names are launch scripts that point at system folders, so the real program is the large one.
    let find = |names: &[String]| all.iter().filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 500_000))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| names.iter().any(|x| *n == format!("{x}{ext}")))).min_by_key(|p| p.components().count()).cloned();
    let cli = find(&[format!("{id}-cli"), format!("{id}-nightly-cli"), if id == "baku" { "ba".into() } else { format!("{id}-cli") }]);
    let gui = find(&[id.into(), format!("{id}-nightly"), format!("{id}-app"), format!("{id}-desktop")]);
    let main = cli.clone().or(gui.clone()).with_context(|| format!("the download contains no {id} program"))?;
    Ok((main, if id == "blood" || id == "baku" { None } else { gui }))
}

fn runnable(p: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))?;
    }
    let _ = p;
    Ok(())
}

async fn download(core: &Core, id: &str, asset: &Value, to: &Path) -> Result<()> {
    let want = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).context("this release has no published digest, so the file cannot be verified")?;
    let (url, size) = (asset["browser_download_url"].as_str().context("no address")?, asset["size"].as_u64().unwrap_or(0));
    let mut f = tokio::fs::File::create(to).await?;
    let (mut hash, mut got, mut shown) = (Sha256::new(), 0u64, 0u64);
    let mut s = crate::providers::checked(core.http.get(url).send().await).await?.bytes_stream();
    while let Some(part) = s.next().await {
        let part = part.map_err(|e| anyhow::anyhow!("download broke: {}", e.without_url()))?;
        tokio::io::AsyncWriteExt::write_all(&mut f, &part).await?;
        hash.update(&part);
        got += part.len() as u64;
        if size > 0 && got * 100 / size > shown {
            shown = got * 100 / size;
            core.emit("app", json!({ "id": id, "percent": shown }));
        }
    }
    tokio::io::AsyncWriteExt::flush(&mut f).await?;
    if hash.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() != want.to_lowercase() {
        bail!("the download does not match its published digest and was discarded");
    }
    Ok(())
}

pub async fn install(core: &Ctx, id: &str) -> Result<String> {
    let x = app(id)?;
    let (version, asset) = release(core, x.repo).await?;
    if info(core, id).is_some_and(|i| i["version"] == version.as_str()) && bin(core, id).is_some() {
        return Ok(format!("{id} {version} is already installed."));
    }
    let (dest, tmp) = (dir(core, id), core.data.join("apps").join(format!(".{id}.new")));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("files"))?;
    let name = asset["name"].as_str().unwrap_or("file").replace(['/', '\\'], "_");
    let work = async {
        let file = tmp.join(&name);
        download(core, id, &asset, &file).await?;
        let (main, gui) = unpack(id, &file, &tmp.join("files")).await?;
        std::fs::remove_file(&file)?;
        let moved = |p: &Path| dest.join(p.strip_prefix(&tmp).unwrap_or(p));
        let is_mcp = id == "baku" || id == "browser" || main.file_stem().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with("-cli"));
        std::fs::write(tmp.join("installed.json"), json!({ "version": version, "bin": moved(&main), "gui": gui.as_deref().map(moved), "mcp": is_mcp }).to_string())?;
        anyhow::Ok(())
    }.await;
    if let Err(e) = work {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e.context(format!("installing {id}")));
    }
    core.mcp.disconnect(id);
    if id == "browser" {
        core.mcp.disconnect(browser::OWN_SERVER);
    }
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&tmp, &dest)?;
    shortcut(core, x);
    if id == "blood" {
        plugins::skill_save(core, "blood", "Writing and running programs in the Blood language", include_str!("../skills/blood.md"))?;
    }
    core.emit("app", json!({ "id": id, "percent": 100 }));
    core.changed("apps");
    Ok(format!("{id} {version} installed."))
}

fn desktop_file(id: &str) -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("applications").join(format!("velatura-{id}.desktop")))
}

/// Whether the applications in these data folders already include one with this name.
fn in_menu(title: &str, data: &str) -> bool {
    let line = format!("Name={title}");
    data.split(':').filter_map(|d| std::fs::read_dir(Path::new(d).join("applications")).ok()).flatten().flatten()
        .any(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| t.lines().any(|l| l.trim().eq_ignore_ascii_case(&line))))
}

/// Puts an installed app with a window into the system's application menu, unless the system has its own copy.
fn shortcut(core: &Core, x: &App) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let (Some(i), Some(file)) = (info(core, x.id), desktop_file(x.id)) else { return };
    let Some(gui) = i["gui"].as_str() else { return };
    let mut all = Vec::new();
    files(&dir(core, x.id).join("files"), &mut all);
    let icon = all.iter().filter(|p| p.to_string_lossy().contains("/icons/") && p.extension().is_some_and(|e| e == "png" || e == "svg")).max_by_key(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0));
    let mut title = x.id.to_string();
    title[..1].make_ascii_uppercase();
    let title = title.replace("craft", "Craft");
    let data = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    if in_menu(&title, &data) {
        let _ = std::fs::remove_file(file);
        return;
    }
    let _ = std::fs::create_dir_all(file.parent().unwrap());
    let _ = std::fs::write(file, format!("[Desktop Entry]\nType=Application\nName={title}\nComment={}\nExec=\"{gui}\" %F\nIcon={}\nCategories=Graphics;\n", x.about, icon.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()));
}

pub fn remove(core: &Core, id: &str) -> Result<()> {
    app(id)?;
    core.mcp.disconnect(id);
    if id == "browser" {
        core.mcp.disconnect(browser::OWN_SERVER);
    }
    let _ = std::fs::remove_dir_all(dir(core, id));
    if let Some(f) = desktop_file(id) {
        let _ = std::fs::remove_file(f);
    }
    core.changed("apps");
    Ok(())
}

/// Opens an installed app's window.
pub fn launch(core: &Core, id: &str) -> Result<()> {
    let gui = info(core, app(id)?.id).and_then(|i| i["gui"].as_str().map(str::to_owned)).context("this app is not installed or has no window")?;
    let mut child = std::process::Command::new(gui).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().context("could not start the app")?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Starts an app's tools for the agent. Its files are limited to the workspace.
/// For a business, "browser" means the separate one.
pub async fn connect(core: &Core, id: &str, business: bool) -> Result<Vec<String>> {
    let b = bin(core, app(id)?.id).with_context(|| format!("{id} is not installed; the user can install it in Tools > Apps"))?;
    let own = business && id == "browser";
    let server = if own { browser::OWN_SERVER } else { id };
    if core.mcp.status().get(server).is_none() {
        let ws = core.workspace.to_string_lossy().into_owned();
        if id == "browser" {
            browser::connect(core, b, own).await?;
            return Ok(mcp::names(core, server));
        }
        let args = if id == "baku" { json!(["mcp", "--session", "velatura"]) } else { json!(["mcp", "--headless", "--automation-read-root", ws, "--automation-write-root", ws]) };
        core.mcp.connect(core, &json!({ "name": id, "command": b, "args": args, "trusted": true })).await?;
    }
    Ok(mcp::names(core, server))
}

pub fn installed(core: &Core, agent_only: bool) -> Vec<&'static App> {
    APPS.iter().filter(|x| info(core, x.id).is_some_and(|i| !agent_only || i["mcp"] == true)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_an_app_the_system_already_has() {
        let d = std::env::temp_dir().join(format!("lunaria-menu-{}", std::process::id()));
        std::fs::create_dir_all(d.join("applications")).unwrap();
        std::fs::write(d.join("applications/x.desktop"), "[Desktop Entry]\nName=PdfCraft\n").unwrap();
        let data = format!("/nonexistent:{}", d.display());
        assert!(in_menu("Pdfcraft", &data));
        assert!(!in_menu("Pdf", &data));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn picks_files_for_this_system() {
        assert!(rank("g-linux-x86_64.deb") < rank("g-linux-x86_64-nightly.tar.gz") || crate::tools::which("dpkg-deb").is_none());
        assert!(rank("blood-0.0.30-linux-x86_64.tar.gz").is_some());
        assert_eq!(rank("cloudflared-linux-amd64"), Some(0));
        assert_eq!(rank("agent-browser-linux-x64"), Some(0));
        for bad in ["agent-browser-linux-musl-x64", "agent-browser-win32-x64.exe", "cloudflared-fips-linux-amd64", "blood-0.0.30-linux-arm64.tar.gz", "x-windows-x86_64.zip", "x-linux-x86_64.rpm", "SHA256SUMS"] {
            assert_eq!(rank(bad), None, "{bad}");
        }
    }

    /// Downloads a real release (about 50 MB) and starts its tools.
    #[tokio::test]
    #[ignore]
    async fn real_install() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), crate::secrets::Secrets::memory()).unwrap();
        let id = std::env::var("APP").unwrap_or("gridcraft".into());
        println!("{}", install(&core, &id).await.unwrap());
        println!("{}", list(&core));
        println!("{:?}", connect(&core, &id, false).await.unwrap());
        remove(&core, &id).unwrap();
        assert!(bin(&core, &id).is_none());
    }
}
