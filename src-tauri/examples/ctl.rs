//! Runs one interface command on a profile without opening the app. Setup scripts and tests use it.
//! Usage: cargo run --example ctl -- <real|folder> <command> [json arguments]. `real` is the installed app's profile; close the app first.
use velatura_lib::{api, automations, core::Core, plugins, secrets::Secrets};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (data, workspace, secrets) = if a[0] == "real" {
        (dirs::data_dir().unwrap().join("app.velatura.desktop"), dirs::document_dir().unwrap_or(dirs::home_dir().unwrap()).join("Velatura"), Secrets::keyring())
    } else {
        (std::path::Path::new(&a[0]).join("data"), std::path::Path::new(&a[0]).join("workspace"), Secrets::memory())
    };
    let core = Core::open(&data, &workspace, secrets)?;
    automations::seed(&core)?;
    plugins::seed(&core)?;
    let args = a.get(2).map(|s| serde_json::from_str(s)).transpose()?.unwrap_or(serde_json::json!({}));
    println!("{}", serde_json::to_string_pretty(&api::dispatch(&core, &a[1], args).await?)?);
    Ok(())
}
