//! ArtCraft Omni API, as documented in storytold/artcraft `_docs/artcraft_omni_api.md`. Keys are enabled per account by ArtCraft.
use crate::{core::Core, providers::checked};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

const BASE: &str = "https://api.storyteller.ai/v1/omni_api";

pub async fn generate(core: &Core, a: &Value) -> Result<String> {
    let kind = a["kind"].as_str().unwrap_or("");
    if !["image", "video"].contains(&kind) {
        bail!("kind must be image or video");
    }
    let mut b = json!({ "model": a["model"], "prompt": a["prompt"], "idempotency_token": uuid::Uuid::new_v4().to_string() });
    if a["aspect_ratio"].is_string() {
        b["aspect_ratio"] = a["aspect_ratio"].clone();
    }
    if kind == "video" && a["duration_seconds"].is_i64() {
        b["duration_seconds"] = a["duration_seconds"].clone();
    }
    if a["image_urls"].as_array().is_some_and(|l| !l.is_empty()) {
        b[if kind == "video" { "reference_image_urls" } else { "image_urls" }] = a["image_urls"].clone();
    }
    let v: Value = checked(core.http.post(format!("{BASE}/generate/{kind}")).bearer_auth(core.secrets.require("artcraft")?).json(&b).send().await).await.context("ArtCraft")?.json().await?;
    let job = v["inference_job_token"].as_str().context("ArtCraft did not return a job")?;
    Ok(format!("ArtCraft accepted the job. Check it with artcraft_status, job \"{job}\"."))
}

pub async fn status(core: &Core, job: &str) -> Result<String> {
    if job.is_empty() || !job.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        bail!("invalid job token");
    }
    let v: Value = checked(core.http.get(format!("{BASE}/job_status/job/{job}")).bearer_auth(core.secrets.require("artcraft")?).send().await).await.context("ArtCraft")?.json().await?;
    let s = &v["state"]["status"];
    Ok(match v["state"]["maybe_result"]["media_links"]["cdn_url"].as_str() {
        Some(url) => format!("Finished: {url}"),
        None => format!("Status: {}, {}%", s["status"].as_str().unwrap_or("unknown"), s["progress_percentage"]),
    })
}
