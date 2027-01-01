//! Web reading and search. Requests to private or local addresses are refused.
use crate::{core::{clip, now, Core}, providers::checked, tools::untrusted};
use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use scraper::{Html, Node, Selector};
use std::{net::{IpAddr, SocketAddr}, time::{Duration, Instant}};

pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_private() || a.is_loopback() || a.is_link_local() || a.is_unspecified() || a.is_broadcast() || a.is_multicast() || a.is_documentation()
                || o[0] == 0 || (o[0] == 100 && (64..128).contains(&o[1])) || (o[0] == 192 && o[1] == 0 && o[2] == 0) || (o[0] == 198 && (18..20).contains(&o[1])) || o[0] >= 240)
        }
        IpAddr::V6(a) => match a.to_ipv4_mapped().or_else(|| (a.segments()[..6] == [0x64, 0xff9b, 0, 0, 0, 0]).then(|| {
            let o = a.octets();
            std::net::Ipv4Addr::new(o[12], o[13], o[14], o[15])
        })) {
            Some(v4) => public_ip(IpAddr::V4(v4)),
            None => (a.segments()[0] & 0xe000) == 0x2000 && a.segments()[0] != 0x2002,
        },
    }
}

/// Follows redirects by hand so that every hop is checked, and connects to the address that was checked.
async fn get(url: &str) -> Result<reqwest::Response> {
    let mut url = reqwest::Url::parse(url).context("not a valid web address")?;
    for _ in 0..6 {
        if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() {
            bail!("only plain http and https addresses can be read");
        }
        let host = url.host_str().context("the address has no host")?.trim_matches(['[', ']']).to_string();
        let port = url.port_or_known_default().unwrap_or(443);
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port)).await.with_context(|| format!("cannot find {host}"))?.collect();
        if addrs.is_empty() || addrs.iter().any(|a| !public_ip(a.ip())) {
            bail!("{host} is a local or private address, which web_fetch may not reach");
        }
        let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).no_proxy().resolve_to_addrs(&host, &addrs)
            .user_agent("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (compatible; Velatura/0.1)").timeout(Duration::from_secs(30)).build()?;
        let r = http.get(url.clone()).header("accept", "text/html,text/plain,application/json;q=0.9,*/*;q=0.5").send().await.map_err(|e| anyhow::anyhow!("could not load {host}: {}", e.without_url()))?;
        if r.status().is_redirection() {
            let to = r.headers().get("location").and_then(|v| v.to_str().ok()).context("redirect without a target")?;
            url = url.join(to)?;
            continue;
        }
        return Ok(checked(Ok(r)).await?);
    }
    bail!("too many redirects")
}

pub fn html_text(html: &str) -> (String, String) {
    let doc = Html::parse_document(html);
    let title = doc.select(&Selector::parse("title").unwrap()).next().map(|t| t.text().collect::<String>().trim().to_string()).unwrap_or_default();
    let mut out = String::new();
    fn walk(n: ego_tree::NodeRef<Node>, out: &mut String) {
        match n.value() {
            Node::Text(t) => {
                let s = t.split_whitespace().collect::<Vec<_>>().join(" ");
                if !s.is_empty() {
                    if !out.ends_with(['\n', ' ']) && !out.is_empty() && t.starts_with(char::is_whitespace) {
                        out.push(' ');
                    }
                    out.push_str(&s);
                    if t.ends_with(char::is_whitespace) {
                        out.push(' ');
                    }
                }
            }
            Node::Element(e) if matches!(e.name(), "script" | "style" | "noscript" | "svg" | "template" | "head" | "nav" | "footer" | "iframe") => {}
            Node::Element(e) => {
                let block = matches!(e.name(), "p" | "div" | "br" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "section" | "article" | "table" | "ul" | "ol" | "pre" | "blockquote");
                if block && !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                if matches!(e.name(), "td" | "th") && !out.ends_with('\n') {
                    out.push_str(" | ");
                }
                n.children().for_each(|c| walk(c, out));
                if block && !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            _ => n.children().for_each(|c| walk(c, out)),
        }
    }
    walk(doc.tree.root(), &mut out);
    (title, out.trim().to_string())
}

/// Models fall back to these when web_search is refused, which the engines forbid and answer with a captcha.
fn results_page(url: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else { return false };
    let host = u.host_str().unwrap_or("").to_lowercase();
    let engine = ["google", "bing", "duckduckgo", "mojeek", "startpage", "yandex", "ecosia", "qwant", "baidu"].iter().any(|e| host.split('.').any(|l| l == *e)) || host == "search.yahoo.com" || host == "search.brave.com";
    let asks = |k: &str| u.query_pairs().any(|(q, _)| q == k);
    engine && (asks("q") || asks("text") || asks("query") || asks("p") || asks("wd"))
}

pub async fn fetch(core: &Core, run: &str, url: &str) -> Result<(String, String)> {
    if results_page(url) {
        bail!("search engines do not allow programs to read their result pages. Use web_search, or open a page whose address you know");
    }
    let r = get(url).await?;
    let kind = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
    if !(kind.is_empty() || kind.starts_with("text/") || kind.contains("json") || kind.contains("xml")) {
        bail!("that address returns {kind}, not text");
    }
    let (mut body, mut s) = (Vec::new(), r.bytes_stream());
    while let Some(p) = s.next().await {
        body.extend_from_slice(&p.map_err(|e| anyhow::anyhow!("download broke: {}", e.without_url()))?);
        if body.len() > 3_000_000 {
            break;
        }
    }
    let raw = String::from_utf8_lossy(&body);
    let (title, text) = if kind.contains("html") || raw.trim_start().starts_with("<!") { html_text(&raw) } else { (String::new(), raw.into_owned()) };
    // Kept so that fact_add can check a quote against what was really on the page.
    core.exec("INSERT INTO fetched(run_id,url,text,ts) VALUES(?,?,?,?) ON CONFLICT(run_id,url) DO UPDATE SET text=excluded.text, ts=excluded.ts", &[&run, &url, &clip(&text, 200_000), &now()])?;
    Ok((title, clip(&text, 20_000)))
}

const REFUSED: &str = "web search is blocked for about ten minutes because DuckDuckGo refuses automated searches. Do not retry and do not try other search engines. Continue with pages whose address you know, mark everything else as an estimate, finish the work, and tell the user that a Brave Search key or a SearXNG address in Settings, Advanced makes research reliable";

pub async fn search(core: &Core, query: &str) -> Result<String> {
    let cfg = core.setting("search");
    let engine = cfg["engine"].as_str().unwrap_or("duckduckgo");
    let mut hits: Vec<(String, String, String)> = Vec::new();
    let t = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
    match engine {
        "brave" => {
            let v: serde_json::Value = checked(core.http.get("https://api.search.brave.com/res/v1/web/search").query(&[("q", query), ("count", "10")])
                .header("x-subscription-token", core.secrets.require("brave")?).send().await).await?.json().await?;
            hits.extend(v["web"]["results"].as_array().into_iter().flatten().map(|r| (t(&r["title"]), t(&r["url"]), html_text(&t(&r["description"])).1)));
        }
        "searxng" => {
            let base = cfg["url"].as_str().filter(|u| !u.is_empty()).context("set the SearXNG address in Settings")?;
            let v: serde_json::Value = checked(core.http.get(format!("{}/search", base.trim_end_matches('/'))).query(&[("q", query), ("format", "json")]).send().await).await?.json().await?;
            hits.extend(v["results"].as_array().into_iter().flatten().take(10).map(|r| (t(&r["title"]), t(&r["url"]), t(&r["content"]))));
        }
        _ => {
            // One search at a time, spaced out; after a refusal none for ten minutes, because insisting prolongs the block.
            static GATE: tokio::sync::Mutex<(Option<Instant>, Option<Instant>)> = tokio::sync::Mutex::const_new((None, None));
            let mut gate = GATE.lock().await;
            if gate.1.is_some_and(|t| t.elapsed() < Duration::from_secs(600)) {
                bail!(REFUSED);
            }
            if let Some(t) = gate.0 {
                tokio::time::sleep(Duration::from_secs(4).saturating_sub(t.elapsed())).await;
            }
            gate.0 = Some(Instant::now());
            let html = checked(core.http.get("https://html.duckduckgo.com/html/").query(&[("q", query)]).send().await).await?.text().await?;
            hits = parse_duckduckgo(&html);
            if hits.is_empty() && !html.contains("No results") {
                gate.1 = Some(Instant::now());
                bail!(REFUSED);
            }
        }
    }
    if hits.is_empty() {
        return Ok("No results.".into());
    }
    Ok(untrusted("web search", &hits.iter().map(|(t, u, d)| format!("{t}\n{u}\n{}", clip(d, 300))).collect::<Vec<_>>().join("\n\n")))
}

fn parse_duckduckgo(html: &str) -> Vec<(String, String, String)> {
    let doc = Html::parse_document(html);
    let (row, link, desc) = (Selector::parse(".result:not(.result--ad)").unwrap(), Selector::parse("a.result__a").unwrap(), Selector::parse(".result__snippet").unwrap());
    doc.select(&row).filter_map(|r| {
        let a = r.select(&link).next()?;
        let href = a.value().attr("href")?;
        let full = if href.starts_with("//") { format!("https:{href}") } else { href.to_string() };
        let url = reqwest::Url::parse(&full).ok()?;
        let target = url.query_pairs().find(|(k, _)| k == "uddg").map(|(_, v)| v.into_owned()).unwrap_or(full);
        Some((a.text().collect::<String>().trim().to_string(), target, r.select(&desc).next().map(|d| d.text().collect::<String>().trim().to_string()).unwrap_or_default()))
    }).take(10).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_pages_are_not_read() {
        for u in ["https://www.bing.com/search?q=a", "https://lite.duckduckgo.com/lite/?q=a", "https://www.google.it/search?q=a", "https://search.brave.com/search?q=a"] {
            assert!(results_page(u), "{u}");
        }
        for u in ["https://ai.google.dev/gemini-api/docs", "https://duckduckgo.com/about", "https://shop.example/search?q=a"] {
            assert!(!results_page(u), "{u}");
        }
    }

    #[test]
    fn private_addresses_are_refused() {
        for a in ["127.0.0.1", "10.1.2.3", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fe80::1", "fd00::1", "::ffff:127.0.0.1", "64:ff9b::7f00:1", "2002:7f00:1::"] {
            assert!(!public_ip(a.parse().unwrap()), "{a}");
        }
        for a in ["1.1.1.1", "93.184.216.34", "2606:4700::1111"] {
            assert!(public_ip(a.parse().unwrap()), "{a}");
        }
    }

    #[tokio::test]
    async fn fetch_refuses_local_targets() {
        for u in ["http://127.0.0.1:11434/", "http://localhost/", "http://[::1]/", "file:///etc/passwd", "http://2130706433/", "https://user@example.com/"] {
            assert!(get(u).await.is_err(), "{u}");
        }
    }

    #[test]
    fn html_and_results() {
        let (t, b) = html_text("<html><head><title>T</title></head><body><script>x()</script><h1>Hi</h1><p>a <b>bold</b> word</p><nav>menu</nav></body></html>");
        assert_eq!((t.as_str(), b.as_str()), ("T", "Hi\na bold word"));
        let r = parse_duckduckgo(r#"<div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fe.com%2Fa&amp;rut=1">E</a><a class="result__snippet">d</a></div>"#);
        assert_eq!(r, [("E".to_string(), "https://e.com/a".to_string(), "d".to_string())]);
    }
}
