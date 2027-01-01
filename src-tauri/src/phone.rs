//! The assistant's phone: one SIP account (RFC 3261), for example from Linphone. It answers everyone by voice. Only the owner's
//! address gets the assistant's abilities; anyone else can talk and leave a message, and reaches no data and no tools.
use crate::{comms, core::{clip, new_id, now, Core, Ctx}, line::Line, live};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use sha2::Digest;
use std::{collections::HashMap, sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex}, time::{Duration, Instant}};
use tokio::{io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt}, sync::{mpsc, oneshot, Notify}};

#[derive(Default)]
pub struct Phone {
    /// The account changed.
    pub wake: Notify,
    orders: Mutex<Option<mpsc::Sender<Order>>>,
    with: Mutex<Option<String>>,
}

enum Order {
    Dial { to: String, purpose: String, studio: Option<Studio>, done: oneshot::Sender<Result<String, String>> },
    HangUp,
}

/// Someone from the user's studio app calls the user: who speaks, and where to send what was said.
pub struct Studio {
    pub name: String,
    pub heard: oneshot::Sender<String>,
}

pub const BUSY: &str = "Another call is running.";

/// What a voice session needs to know about the call it speaks in.
pub struct Caller {
    pub line: Arc<Line>,
    pub end: Arc<AtomicBool>,
    pub who: String,
    pub owner: bool,
    pub outgoing: bool,
    pub purpose: String,
    pub transcript: Mutex<String>,
    /// Such a call reaches no data and no tools, also when the user answers: its purpose was written by another model.
    pub studio: Option<String>,
    heard: Mutex<Option<oneshot::Sender<String>>>,
}

// ---------------------------------------------------------------- messages

#[derive(Clone, Default, Debug)]
struct Msg {
    /// Empty in a response.
    method: String,
    code: u16,
    reason: String,
    h: HashMap<String, Vec<String>>,
    body: String,
}

impl Msg {
    fn one(&self, k: &str) -> &str {
        self.h.get(k).and_then(|v| v.first()).map_or("", String::as_str)
    }
}

/// Commas separate values, except inside quotes and angle brackets.
fn split(v: &str) -> Vec<String> {
    let (mut out, mut part, mut quoted, mut angle) = (Vec::new(), String::new(), false, 0);
    for c in v.chars() {
        match c {
            '"' => quoted = !quoted,
            '<' if !quoted => angle += 1,
            '>' if !quoted => angle -= 1,
            ',' if !quoted && angle == 0 => { out.push(std::mem::take(&mut part).trim().to_string()); continue; }
            _ => {}
        }
        part.push(c);
    }
    out.push(part.trim().to_string());
    out.retain(|p| !p.is_empty());
    out
}

fn parse(head: &str, body: String) -> Option<Msg> {
    let head = head.replace("\r\n ", " ").replace("\r\n\t", " ");
    let mut lines = head.split("\r\n");
    let first: Vec<&str> = lines.next()?.splitn(3, ' ').collect();
    let mut m = Msg { body, ..Default::default() };
    match first[..] {
        ["SIP/2.0", code, ref rest @ ..] => { m.code = code.parse().ok()?; m.reason = rest.first().unwrap_or(&"").to_string(); }
        [method, _, "SIP/2.0"] => m.method = method.into(),
        _ => return None,
    }
    for l in lines {
        let Some((k, v)) = l.split_once(':') else { continue };
        let k = k.trim().to_lowercase();
        let k = match k.as_str() { "v" => "via", "f" => "from", "t" => "to", "m" => "contact", "i" => "call-id", "l" => "content-length", _ => &k }.to_string();
        let v = if ["via", "route", "record-route", "contact"].contains(&k.as_str()) { split(v) } else { vec![v.trim().to_string()] };
        m.h.entry(k).or_default().extend(v);
    }
    Some(m)
}

/// Takes the next whole message out of what the connection delivered.
fn frame(b: &mut Vec<u8>) -> Result<Option<Msg>> {
    loop {
        let blank = b.iter().take_while(|c| matches!(c, b'\r' | b'\n')).count();
        b.drain(..blank);
        let Some(end) = b.windows(4).position(|w| w == b"\r\n\r\n") else {
            if b.len() > 1 << 20 { bail!("the server sent an endless message"); }
            return Ok(None);
        };
        let head = String::from_utf8_lossy(&b[..end]).into_owned();
        let n = parse(&head, String::new()).and_then(|m| m.one("content-length").parse::<usize>().ok()).unwrap_or(0);
        if n > 1 << 18 { bail!("the server sent an endless message"); }
        if b.len() < end + 4 + n {
            return Ok(None);
        }
        let body = String::from_utf8_lossy(&b[end + 4..end + 4 + n]).into_owned();
        b.drain(..end + 4 + n);
        if let Some(m) = parse(&head, body) {
            return Ok(Some(m));
        }
    }
}

/// The address between angle brackets, and the tag after it.
fn person(v: &str) -> (String, String) {
    let (uri, rest) = match (v.find('<'), v.rfind('>')) {
        (Some(a), Some(b)) if a < b => (&v[a + 1..b], &v[b + 1..]),
        _ => v.split_once(';').unwrap_or((v, "")),
    };
    let tag = rest.split(';').find_map(|p| p.trim().strip_prefix("tag=")).unwrap_or("");
    (uri.trim().to_string(), tag.to_string())
}

/// "anna", "anna@example.com" or "sip:anna@example.com;x" as anna@example.com.
pub fn address(v: &str, domain: &str) -> Option<String> {
    let t = v.trim();
    let t = t.strip_prefix("sips:").or(t.strip_prefix("sip:")).unwrap_or(t).split([';', '?']).next()?;
    let (u, d) = t.split_once('@').unwrap_or((t, domain));
    let ok = |s: &str, extra: &str| !s.is_empty() && s.len() < 120 && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c));
    (ok(u, "+-_.~%*#") && ok(d, ".-:")).then(|| format!("{u}@{d}").to_lowercase())
}

fn param<'a>(v: &'a str, k: &str) -> Option<&'a str> {
    v.split(';').skip(1).find_map(|p| p.trim().strip_prefix(k)?.strip_prefix('=')).filter(|v| !v.is_empty())
}

/// Proves that the password is known without sending it.
fn digest(challenges: &[String], method: &str, uri: &str, user: &str, pass: &str, cnonce: &str) -> Option<String> {
    let fields = |c: &str| split(&c[7..]).iter().filter_map(|p| p.split_once('=').map(|(k, v)| (k.trim().to_lowercase(), v.trim().trim_matches('"').to_string()))).collect::<HashMap<_, _>>();
    let mut all: Vec<_> = challenges.iter().filter(|c| c.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("digest "))).map(|c| fields(c))
        .filter(|f| f.contains_key("nonce") && matches!(f.get("algorithm").map(|a| a.to_uppercase()).as_deref(), None | Some("MD5" | "SHA-256"))).collect();
    all.sort_by_key(|f| f.get("algorithm").is_none_or(|a| a.eq_ignore_ascii_case("MD5")));
    let f = all.first()?;
    let (sha, realm, nonce) = (f.get("algorithm").is_some_and(|a| a.eq_ignore_ascii_case("SHA-256")), f.get("realm")?, &f["nonce"]);
    let h = |s: String| -> String {
        let b = if sha { sha2::Sha256::digest(s).to_vec() } else { md5::Md5::digest(s).to_vec() };
        b.iter().map(|b| format!("{b:02x}")).collect()
    };
    let (a1, a2) = (h(format!("{user}:{realm}:{pass}")), h(format!("{method}:{uri}")));
    let qop = f.get("qop").is_some_and(|q| q.split(',').any(|x| x.trim() == "auth"));
    let r = if qop { h(format!("{a1}:{nonce}:00000001:{cnonce}:auth:{a2}")) } else { h(format!("{a1}:{nonce}:{a2}")) };
    Some(format!("Digest username=\"{user}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"{uri}\", response=\"{r}\", algorithm={}{}{}", if sha { "SHA-256" } else { "MD5" },
        f.get("opaque").map(|o| format!(", opaque=\"{o}\"")).unwrap_or_default(), if qop { format!(", qop=auth, nc=00000001, cnonce=\"{cnonce}\"") } else { String::new() }))
}

// ---------------------------------------------------------------- the phone

#[derive(Clone)]
struct Req {
    method: &'static str,
    uri: String,
    to: String,
    from: String,
    call: String,
    cseq: u32,
    extra: Vec<String>,
    body: String,
    tried: bool,
    at: Instant,
}

struct Call {
    id: String,
    who: String,
    my_tag: String,
    their_tag: String,
    /// Where requests inside the call go.
    contact: String,
    route: Vec<String>,
    cseq: u32,
    /// The invitation I received, until the call ends.
    invite: Option<Msg>,
    /// Branch and text of my invitation, to cancel it.
    sent: Option<(String, Req)>,
    ringing: bool,
    cancel: bool,
    active: bool,
    secure: bool,
    /// The confirmation or answer, repeated until the other side has it.
    again: Option<(String, Instant, Duration)>,
    confirm: String,
    line: Arc<Line>,
    sound: Option<tokio::task::JoinHandle<()>>,
    caller: Arc<Caller>,
    done: Option<oneshot::Sender<Result<String, String>>>,
    began: Instant,
    /// The last time the other phone said that the call exists, the last question, and how often it denied it.
    alive: Instant,
    asked: Instant,
    gone: u8,
    warned: bool,
    /// Their program and where their sound goes, for the log.
    about: String,
}

struct Account {
    user: String,
    domain: String,
    pass: String,
    tcp: bool,
    instance: String,
}

struct Station<'a> {
    core: &'a Ctx,
    a: Account,
    out: Box<dyn AsyncWrite + Send + Unpin>,
    ip: String,
    /// The address the server sees, which a router may have changed.
    public: String,
    asked: HashMap<String, Req>,
    reg: (String, String, u32),
    renew: Option<Instant>,
    /// Outlives this connection: the sound does not run over it.
    call: &'a mut Option<Call>,
    over: mpsc::Sender<String>,
}

fn tag() -> String {
    format!("{}{}", new_id(), new_id())
}

fn about(m: &Msg) -> String {
    let agent = Some(m.one("user-agent")).filter(|a| !a.is_empty()).unwrap_or(m.one("server"));
    format!("{} | {}", clip(agent, 80), m.body.lines().filter(|l| l.starts_with("c=") || l.starts_with("m=")).collect::<Vec<_>>().join(" "))
}

/// Forgets the call. The voice session notices and stores what was said.
fn finish(core: &Core, call: &mut Option<Call>, why: &str) {
    let Some(mut c) = call.take() else { return };
    c.caller.end.store(true, Ordering::Relaxed);
    if let Some(s) = c.sound.take() {
        s.abort();
        let n = *c.line.seen.lock().unwrap();
        core.audit("system", "phone call", "external", "ended", &format!("{why} After {} s. Sound packets: {} sent, {} arrived, {} heard, {} not decrypted.{} {}", c.began.elapsed().as_secs(), n.sent, n.got, n.heard, n.locked, if c.confirm.is_empty() { " Never confirmed by the other phone." } else { "" }, c.about));
    }
    if let Some(d) = c.done.take() {
        let _ = d.send(Err(why.into()));
    }
    *core.phone.with.lock().unwrap() = None;
    core.changed("phone");
}

/// An error that trying again cannot cure.
#[derive(Debug)]
struct Refused;
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("The SIP service does not accept this address and password. Linphone also says this when the account was not confirmed by email.")
    }
}
impl std::error::Error for Refused {}

impl Station<'_> {
    fn transport(&self) -> &'static str {
        if self.a.tcp { "TCP" } else { "TLS" }
    }
    fn me(&self) -> String {
        format!("sip:{}@{}", self.a.user, self.a.domain)
    }
    fn contact(&self) -> String {
        format!("Contact: <sip:{}@{};transport={}>", self.a.user, self.public, self.transport().to_lowercase())
    }
    async fn write(&mut self, s: &str) -> Result<()> {
        tokio::time::timeout(Duration::from_secs(10), self.out.write_all(s.as_bytes())).await.context("the SIP server stopped reading")??;
        Ok(self.out.flush().await?)
    }
    fn compose(&self, q: &Req, method: &str, branch: &str) -> String {
        let (body, extra): (&str, Vec<&String>) = if ["ACK", "CANCEL"].contains(&method) { ("", q.extra.iter().filter(|e| ["Route:", "Authorization:", "Proxy-Authorization:"].iter().any(|k| e.starts_with(k))).collect()) } else { (&q.body, q.extra.iter().collect()) };
        format!("{method} {} SIP/2.0\r\nVia: SIP/2.0/{} {};rport;branch={branch}\r\nMax-Forwards: 70\r\nFrom: {}\r\nTo: {}\r\nCall-ID: {}\r\nCSeq: {} {method}\r\n{}User-Agent: Lunaria\r\n{}Content-Length: {}\r\n\r\n{body}",
            q.uri, self.transport(), self.ip, q.from, q.to, q.call, q.cseq, extra.iter().map(|e| format!("{e}\r\n")).collect::<String>(), if body.is_empty() { "" } else { "Content-Type: application/sdp\r\n" }, body.len())
    }
    async fn ask(&mut self, mut q: Req) -> Result<()> {
        q.at = Instant::now();
        let branch = format!("z9hG4bK{}", tag());
        let text = self.compose(&q, q.method, &branch);
        if let (true, Some(c)) = (q.method == "INVITE", self.call.as_mut().filter(|c| c.id == q.call)) {
            c.sent = Some((branch.clone(), q.clone()));
            c.ringing = false;
        }
        self.asked.insert(branch, q);
        self.write(&text).await
    }
    async fn register(&mut self, seconds: u32) -> Result<()> {
        self.reg.2 += 1;
        let me = self.me();
        let extra = vec![format!("{};+sip.instance=\"<urn:uuid:{}>\";expires={seconds}", self.contact(), self.a.instance), format!("Expires: {seconds}"), "Supported: path, outbound".into()];
        let q = Req { method: "REGISTER", uri: format!("sip:{}", self.a.domain), to: format!("<{me}>"), from: format!("<{me}>;tag={}", self.reg.1), call: self.reg.0.clone(), cseq: self.reg.2, extra, body: String::new(), tried: false, at: Instant::now() };
        self.ask(q).await
    }
    fn reply_text(&self, q: &Msg, code: u16, reason: &str, tag: &str, sdp: &str) -> String {
        let copy = |k: &str, name: &str| q.h.get(k).into_iter().flatten().map(|v| format!("{name}: {v}\r\n")).collect::<String>();
        let to = q.one("to");
        let to = if tag.is_empty() || !person(to).1.is_empty() { to.to_string() } else { format!("{to};tag={tag}") };
        format!("SIP/2.0 {code} {reason}\r\n{}{}From: {}\r\nTo: {to}\r\nCall-ID: {}\r\nCSeq: {}\r\n{}\r\nAllow: INVITE, ACK, CANCEL, BYE, OPTIONS, INFO, UPDATE, NOTIFY, MESSAGE\r\nUser-Agent: Lunaria\r\n{}Content-Length: {}\r\n\r\n{sdp}",
            copy("via", "Via"), if code < 300 { copy("record-route", "Record-Route") } else { String::new() }, q.one("from"), q.one("call-id"), q.one("cseq"), self.contact(), if sdp.is_empty() { "" } else { "Content-Type: application/sdp\r\n" }, sdp.len())
    }
    async fn reply(&mut self, q: &Msg, code: u16, reason: &str, tag: &str) -> Result<()> {
        let t = self.reply_text(q, code, reason, tag, "");
        self.write(&t).await
    }
    /// A request inside the running call.
    fn within(&mut self, method: &'static str) -> Option<Req> {
        let me = self.me();
        let c = self.call.as_mut()?;
        c.cseq += 1;
        Some(Req { method, uri: c.contact.clone(), to: format!("<sip:{}>;tag={}", c.who, c.their_tag), from: format!("<{me}>;tag={}", c.my_tag), call: c.id.clone(), cseq: c.cseq, extra: c.route.iter().map(|r| format!("Route: {r}")).collect(), body: String::new(), tried: false, at: Instant::now() })
    }
    fn finish(&mut self, why: &str) {
        finish(self.core, self.call, why);
    }
    async fn hang_up(&mut self) -> Result<()> {
        let Some(c) = self.call.as_mut() else { return Ok(()) };
        if c.active {
            let q = self.within("BYE").context("no call")?;
            self.finish("The call was ended.");
            return self.ask(q).await;
        }
        // An invitation can be cancelled only after the first reaction to it.
        c.cancel = true;
        if let (true, Some((branch, q))) = (c.ringing, c.sent.clone()) {
            let t = self.compose(&q, "CANCEL", &branch);
            self.write(&t).await?;
        }
        Ok(())
    }
    /// Gives the call to the voice session.
    fn talk(&mut self) {
        let Some(c) = self.call.as_mut() else { return };
        c.active = true;
        c.sound = Some(c.line.run());
        *self.core.phone.with.lock().unwrap() = Some(c.who.clone());
        self.core.changed("phone");
        self.core.audit("system", "phone call", "external", "started", &c.who);
        let (core, caller, id, over) = (self.core.clone(), c.caller.clone(), c.id.clone(), self.over.clone());
        tokio::spawn(async move {
            let r = live::call(&core, &caller).await;
            let _ = over.send(id.clone()).await;
            let mut text = caller.transcript.lock().unwrap().trim().to_string();
            if let Some(h) = caller.heard.lock().unwrap().take() {
                let _ = h.send(text.clone());
            }
            if let Err(e) = r {
                text = format!("{text}\n\nThe voice stopped: {e:#}").trim().to_string();
            }
            let subject = if caller.outgoing { "Call made" } else { "Call answered" };
            let m = comms::Incoming { channel: "call", external_id: id, thread: caller.who.clone(), sender: caller.who.clone(), recipient: "me".into(), subject: subject.into(), body: if text.is_empty() { "Nothing was said.".into() } else { text }, ts: now(), ..Default::default() };
            if let Err(e) = comms::store(&core, m) {
                core.notify("Phone", &format!("The call could not be saved: {e:#}"));
            }
        });
    }
    async fn invite(&mut self, to: String, purpose: String, studio: Option<Studio>, secure: bool, done: Option<oneshot::Sender<Result<String, String>>>) -> Result<()> {
        let line = Line::open().await?;
        let owner = studio.is_none() && owner(self.core).is_some_and(|o| o == to);
        let (studio, heard) = studio.map_or((None, None), |s| (Some(s.name), Some(s.heard)));
        let caller = Arc::new(Caller { line: line.clone(), end: Default::default(), who: to.clone(), owner, outgoing: true, purpose, transcript: Default::default(), studio, heard: Mutex::new(heard) });
        let (id, my_tag, me) = (tag(), new_id(), self.me());
        let q = Req { method: "INVITE", uri: format!("sip:{to}"), to: format!("<sip:{to}>"), from: format!("<{me}>;tag={my_tag}"), call: id.clone(), cseq: 1, extra: vec![self.contact(), "Allow: INVITE, ACK, CANCEL, BYE, OPTIONS, INFO, UPDATE, NOTIFY, MESSAGE".into()], body: line.offer(self.ip.rsplit_once(':').map_or("", |x| x.0), secure), tried: false, at: Instant::now() };
        *self.call = Some(Call { id, who: to, my_tag, their_tag: String::new(), contact: String::new(), route: vec![], cseq: 1, invite: None, sent: None, ringing: false, cancel: false, active: false, secure, again: None, confirm: String::new(), line, sound: None, caller, done, began: Instant::now(), alive: Instant::now(), asked: Instant::now(), gone: 0, warned: false, about: String::new() });
        self.ask(q).await
    }

    async fn response(&mut self, r: Msg) -> Result<()> {
        let branch = r.h.get("via").and_then(|v| param(v.first()?, "branch")).unwrap_or("").to_string();
        let Some(q) = self.asked.get(&branch).cloned() else {
            // The answer to my invitation again: my confirmation was lost.
            if let Some(t) = self.call.as_ref().filter(|c| r.code == 200 && r.one("cseq").ends_with("INVITE") && c.id == r.one("call-id")).map(|c| c.confirm.clone()) {
                self.write(&t).await?;
            }
            return Ok(());
        };
        if r.one("cseq").ends_with("CANCEL") {
            return Ok(());
        }
        let mine = self.call.as_ref().is_some_and(|c| c.id == q.call);
        if r.code < 200 {
            if let (true, Some(c)) = (q.method == "INVITE" && mine, self.call.as_mut()) {
                let first = !c.ringing;
                c.ringing = true;
                if first && c.cancel {
                    return self.hang_up().await;
                }
            }
            return Ok(());
        }
        self.asked.remove(&branch);
        if q.method == "INVITE" && r.code >= 300 {
            let t = self.compose(&Req { to: r.one("to").into(), ..q.clone() }, "ACK", &branch);
            self.write(&t).await?;
        }
        let (ask, give) = if r.code == 407 { ("proxy-authenticate", "Proxy-Authorization") } else { ("www-authenticate", "Authorization") };
        if [401, 407].contains(&r.code) && !q.tried {
            if let Some(p) = digest(r.h.get(ask).map_or(&[], Vec::as_slice), q.method, &q.uri, &self.a.user, &self.a.pass, &new_id()) {
                let mut q = Req { cseq: q.cseq + 1, tried: true, ..q };
                // Kept with the request, because the confirmation of an answered call must repeat it.
                q.extra.push(format!("{give}: {p}"));
                if q.method == "REGISTER" {
                    self.reg.2 = q.cseq;
                } else if let (true, Some(c)) = (mine, self.call.as_mut()) {
                    c.cseq = c.cseq.max(q.cseq);
                }
                return self.ask(q).await;
            }
        }
        match q.method {
            "REGISTER" => self.registered(&q, &r).await,
            "INVITE" if mine => self.answered(&q, &r).await,
            "OPTIONS" if mine => {
                if let Some(c) = self.call.as_mut() {
                    match r.code {
                        481 => c.gone += 1,
                        408 | 480 | 500.. => {}
                        _ => (c.alive, c.gone) = (Instant::now(), 0),
                    }
                    if c.gone > 1 {
                        self.finish("The other phone says that the call is over.");
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
    async fn registered(&mut self, q: &Req, r: &Msg) -> Result<()> {
        if q.extra.iter().any(|e| e == "Expires: 0") {
            return self.register(600).await;
        }
        match r.code {
            200..300 => {}
            423 => return self.register(r.one("min-expires").parse().unwrap_or(3600)).await,
            401 | 403 | 404 | 407 => return Err(Refused.into()),
            c => bail!("the SIP service refused the registration ({c} {})", r.reason),
        }
        // Behind a router only the server knows the address calls must use.
        let via = r.one("via");
        let (ip, port) = self.ip.rsplit_once(':').unwrap_or((&self.ip, "0"));
        let seen = format!("{}:{}", param(via, "received").unwrap_or(ip), param(via, "rport").unwrap_or(port));
        if self.public == self.ip && seen != self.ip {
            self.register(0).await?;
            self.public = seen;
            return Ok(());
        }
        let lasts: u64 = r.h.get("contact").into_iter().flatten().filter_map(|c| param(c, "expires")?.parse().ok()).max().or(r.one("expires").parse().ok()).unwrap_or(600);
        self.renew = Some(Instant::now() + Duration::from_secs((lasts * 6 / 10).clamp(30, 300)));
        state(self.core, json!({ "ok": true }));
        Ok(())
    }
    async fn answered(&mut self, q: &Req, r: &Msg) -> Result<()> {
        let Some(c) = self.call.as_mut() else { return Ok(()) };
        if r.code >= 300 {
            // Some services know no encryption between phones.
            if c.secure && !c.cancel && [406, 415, 488].contains(&r.code) {
                let (to, purpose, done) = (c.who.clone(), c.caller.purpose.clone(), c.done.take());
                let heard = c.caller.heard.lock().unwrap().take();
                let studio = c.caller.studio.clone().zip(heard).map(|(name, heard)| Studio { name, heard });
                self.finish("");
                return self.invite(to, purpose, studio, false, done).await;
            }
            let why = match r.code { 486 | 600 | 603 => "They are busy or declined the call.".into(), 404 | 604 => "This address does not exist.".into(), 408 | 410 | 480 => "Their phone cannot be reached.".into(), 487 => "Nobody answered.".into(), n => format!("The call failed ({n} {}).", clip(&r.reason, 80)) };
            self.finish(&why);
            return Ok(());
        }
        c.their_tag = person(r.one("to")).1;
        c.contact = Some(person(r.one("contact")).0).filter(|u| !u.is_empty()).unwrap_or(q.uri.clone());
        c.route = r.h.get("record-route").map(|v| v.iter().rev().cloned().collect()).unwrap_or_default();
        let (uri, route, cancelled, secure) = (c.contact.clone(), c.route.iter().map(|r| format!("Route: {r}")).chain(q.extra.iter().filter(|e| e.contains("uthorization: ")).cloned()).collect(), c.cancel, c.secure);
        c.about = about(r);
        let accepted = c.line.accept(&r.body, secure);
        let t = self.compose(&Req { uri, to: r.one("to").into(), extra: route, ..q.clone() }, "ACK", &format!("z9hG4bK{}", tag()));
        self.write(&t).await?;
        let Some(c) = self.call.as_mut() else { return Ok(()) };
        (c.confirm, c.active) = (t, true);
        if let (false, Err(e)) = (cancelled, &accepted) {
            if let Some(d) = c.done.take() {
                let _ = d.send(Err(format!("{e:#}")));
            }
        }
        if cancelled || accepted.is_err() {
            return self.hang_up().await;
        }
        if let Some(d) = c.done.take() {
            let _ = d.send(Ok(format!("{} answered and the conversation is running. What was said appears under Messages, Calls when it ends.", c.who)));
        }
        self.talk();
        Ok(())
    }

    async fn request(&mut self, q: Msg) -> Result<()> {
        let mine = self.call.as_ref().is_some_and(|c| c.id == q.one("call-id"));
        let inside = !person(q.one("to")).1.is_empty();
        let ip = self.ip.rsplit_once(':').map_or("", |x| x.0).to_string();
        match q.method.as_str() {
            "ACK" => { if let (true, Some(c)) = (mine, self.call.as_mut()) { c.again = None; c.confirm = "yes".into(); } Ok(()) }
            "BYE" => {
                self.reply(&q, if mine { 200 } else { 481 }, if mine { "OK" } else { "Call Does Not Exist" }, "").await?;
                if mine { self.finish("They hung up."); }
                Ok(())
            }
            "CANCEL" => self.reply(&q, 200, "OK", &new_id()).await,
            "INVITE" | "UPDATE" if inside => {
                let Some(c) = self.call.as_ref().filter(|c| mine && c.their_tag == person(q.one("from")).1) else { return self.reply(&q, 481, "Call Does Not Exist", "").await };
                let t = if q.method == "UPDATE" && q.body.is_empty() { self.reply_text(&q, 200, "OK", "", "") } else {
                    match c.line.answer(&q.body, &ip) { Ok(s) => self.reply_text(&q, 200, "OK", "", &s), Err(_) => self.reply_text(&q, 488, "Not Acceptable Here", "", "") }
                };
                self.write(&t).await
            }
            "INVITE" if mine => Ok(()),
            "INVITE" => self.incoming(q, &ip).await,
            "OPTIONS" if inside && !mine => self.reply(&q, 481, "Call Does Not Exist", "").await,
            "OPTIONS" | "INFO" | "NOTIFY" | "MESSAGE" => self.reply(&q, 200, "OK", &new_id()).await,
            _ => self.reply(&q, 405, "Method Not Allowed", &new_id()).await,
        }
    }
    async fn incoming(&mut self, q: Msg, ip: &str) -> Result<()> {
        self.reply(&q, 100, "Trying", "").await?;
        let (uri, their_tag) = person(q.one("from"));
        let who = address(&uri, &self.a.domain).unwrap_or_else(|| "unknown".into());
        if self.call.is_some() {
            self.core.notify("Missed call", &format!("{who} called during another call."));
            return self.reply(&q, 486, "Busy Here", &new_id()).await;
        }
        if !live::available(self.core) {
            self.core.notify("Missed call", &format!("{who} called, but answering needs a Google Gemini key."));
            return self.reply(&q, 480, "Temporarily Unavailable", &new_id()).await;
        }
        let line = Line::open().await?;
        let sdp = match line.answer(&q.body, ip) {
            Ok(s) => s,
            Err(e) => {
                self.core.notify("Missed call", &format!("{who} called, but {e:#}."));
                return self.reply(&q, 488, "Not Acceptable Here", &new_id()).await;
            }
        };
        let my_tag = new_id();
        self.reply(&q, 180, "Ringing", &my_tag).await?;
        let caller = Arc::new(Caller { line: line.clone(), end: Default::default(), owner: owner(self.core).is_some_and(|o| o == who), who: who.clone(), outgoing: false, purpose: String::new(), transcript: Default::default(), studio: None, heard: Default::default() });
        let ok = self.reply_text(&q, 200, "OK", &my_tag, &sdp);
        let contact = Some(person(q.one("contact")).0).filter(|u| !u.is_empty()).unwrap_or(uri);
        let about = about(&q);
        *self.call = Some(Call { id: q.one("call-id").into(), who, my_tag, their_tag, contact, route: q.h.get("record-route").cloned().unwrap_or_default(), cseq: 100, invite: Some(q), sent: None, ringing: false, cancel: false, active: false, secure: false, again: Some((ok.clone(), Instant::now(), Duration::from_millis(500))), confirm: String::new(), line, sound: None, caller, done: None, began: Instant::now(), alive: Instant::now(), asked: Instant::now(), gone: 0, warned: false, about });
        self.write(&ok).await?;
        self.talk();
        Ok(())
    }
    /// Renewals, repeats and time limits.
    async fn clock(&mut self) -> Result<()> {
        let now = Instant::now();
        if self.asked.values().any(|q| q.method == "REGISTER" && q.at.elapsed() > Duration::from_secs(32)) {
            bail!("the SIP server does not answer");
        }
        self.asked.retain(|_, q| q.at.elapsed() < Duration::from_secs(120));
        if self.renew.is_some_and(|t| t <= now) {
            self.renew = None;
            self.register(600).await?;
        }
        let Some(c) = self.call.as_mut() else { return Ok(()) };
        if !c.active && c.invite.is_none() && c.began.elapsed() > Duration::from_secs(if c.cancel { 60 } else { 45 }) {
            if c.cancel {
                self.finish("Nobody answered.");
                return Ok(());
            }
            return self.hang_up().await;
        }
        if let Some((t, at, wait)) = c.again.as_mut().filter(|a| a.1.elapsed() > a.2) {
            (*at, *wait) = (now, (*wait * 2).min(Duration::from_secs(4)));
            let t = t.clone();
            if c.began.elapsed() > Duration::from_secs(32) {
                c.again = None;
            }
            return self.write(&t).await;
        }
        if !c.active {
            return Ok(());
        }
        let n = *c.line.seen.lock().unwrap();
        if n.heard == 0 && !c.warned && c.began.elapsed() > Duration::from_secs(10) {
            c.warned = true;
            let why = if n.locked > 0 { "their sound arrives but cannot be decrypted" } else if n.got > 0 { "their sound arrives in an unexpected form" } else { "no sound arrives from their phone. Check that the calling app may use the microphone" };
            self.core.notify("Phone", &format!("Lunaria cannot hear the other side: {why}."));
        }
        // Silence never ends a call. The other phone is asked whether the call still exists.
        if n.last.elapsed() < Duration::from_secs(20) {
            c.alive = now;
        } else if c.alive.elapsed() > Duration::from_secs(600) {
            return self.hang_up().await;
        } else if c.asked.elapsed() > Duration::from_secs(20) {
            c.asked = now;
            if let Some(q) = self.within("OPTIONS") {
                return self.ask(q).await;
            }
        }
        Ok(())
    }
}

fn state(core: &Core, v: Value) {
    if core.setting("_phone_state") != v {
        let _ = core.set_setting("_phone_state", &v);
        core.changed("phone");
    }
}

fn owner(core: &Core) -> Option<String> {
    let s = core.setting("sip");
    let domain = s["address"].as_str()?.split_once('@')?.1.to_string();
    address(s["owner"].as_str().filter(|o| !o.trim().is_empty())?, &domain)
}

pub fn status(core: &Core) -> Value {
    json!({ "state": core.setting("_phone_state"), "call": *core.phone.with.lock().unwrap() })
}

/// Keeps the account connected while the phone is on.
pub async fn serve(core: Ctx) {
    // What the last start left says nothing about this one.
    state(&core, Value::Null);
    let mut wait = 3;
    let mut call = None;
    let (over, mut ended) = mpsc::channel(4);
    loop {
        let s = core.setting("sip");
        if s["enabled"] != true {
            state(&core, Value::Null);
            core.phone.wake.notified().await;
            continue;
        }
        let began = Instant::now();
        let r = tokio::select! {
            r = connect(&core, &s, &mut call, &over, &mut ended) => r,
            // A changed account starts over.
            _ = core.phone.wake.notified() => { finish(&core, &mut call, "The account was changed."); core.phone.orders.lock().unwrap().take(); wait = 3; continue; }
        };
        core.phone.orders.lock().unwrap().take();
        // A running call goes on while the connection comes back.
        if call.as_ref().is_some_and(|c: &Call| !c.active) {
            finish(&core, &mut call, "The connection to the SIP service was lost.");
        }
        let e = r.err().unwrap_or_else(|| anyhow::anyhow!("the connection was closed"));
        state(&core, json!({ "error": format!("{e:#}") }));
        if began.elapsed() > Duration::from_secs(120) {
            wait = 3;
        }
        let pause = if e.is::<Refused>() { 3600 } else if call.is_some() { 1 } else { wait };
        let _ = tokio::time::timeout(Duration::from_secs(pause), core.phone.wake.notified()).await;
        wait = (wait * 2).min(60);
    }
}

async fn connect(core: &Ctx, s: &Value, call: &mut Option<Call>, over: &mpsc::Sender<String>, ended: &mut mpsc::Receiver<String>) -> Result<()> {
    let full = address(s["address"].as_str().unwrap_or(""), "sip.linphone.org").context("the SIP address is not valid, for example name@sip.linphone.org")?;
    let (user, domain) = full.split_once('@').context("the SIP address has no domain")?;
    let (host, port) = domain.split_once(':').map_or((domain, None), |(h, p)| (h, p.parse::<u16>().ok()));
    let tcp = s["transport"] == "tcp";
    let pass = core.secrets.require("sip")?;
    let mut instance = core.setting("_phone_instance").as_str().unwrap_or("").to_string();
    if instance.is_empty() {
        instance = uuid::Uuid::new_v4().to_string();
        core.set_setting("_phone_instance", &json!(instance))?;
    }
    let sock = tokio::time::timeout(Duration::from_secs(12), tokio::net::TcpStream::connect((host, port.unwrap_or(if tcp { 5060 } else { 5061 })))).await.context("the SIP server does not answer")?.context("the SIP server cannot be reached")?;
    sock.set_nodelay(true)?;
    let ip = sock.local_addr()?.to_string();
    let (read, out): (Box<dyn AsyncRead + Send + Unpin>, Box<dyn AsyncWrite + Send + Unpin>) = if tcp {
        let (r, w) = tokio::io::split(sock);
        (Box::new(r), Box::new(w))
    } else {
        let t = tokio_native_tls::TlsConnector::from(native_tls::TlsConnector::new()?);
        let (r, w) = tokio::io::split(tokio::time::timeout(Duration::from_secs(12), t.connect(host, sock)).await.context("the SIP server does not answer")?.context("the SIP server's encryption")?);
        (Box::new(r), Box::new(w))
    };
    let (orders, mut ordered) = mpsc::channel(4);
    *core.phone.orders.lock().unwrap() = Some(orders);
    let mut st = Station { core, a: Account { user: user.into(), domain: domain.into(), pass, tcp, instance }, out, public: ip.clone(), ip, asked: HashMap::new(), reg: (tag(), new_id(), 0), renew: None, call, over: over.clone() };
    st.register(600).await?;
    let mut read = read;
    let (mut buf, mut chunk) = (Vec::new(), vec![0u8; 16384]);
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut alive = tokio::time::interval(Duration::from_secs(28));
    loop {
        tokio::select! {
            n = read.read(&mut chunk) => {
                let n = n.context("the connection to the SIP service broke")?;
                if n == 0 { bail!("the SIP service closed the connection"); }
                buf.extend_from_slice(&chunk[..n]);
                while let Some(m) = frame(&mut buf)? {
                    if m.method.is_empty() { st.response(m).await? } else { st.request(m).await? }
                }
            }
            _ = tick.tick() => st.clock().await?,
            _ = alive.tick() => st.write("\r\n\r\n").await?,
            Some(id) = ended.recv() => if st.call.as_ref().is_some_and(|c| c.id == id) { st.hang_up().await? },
            Some(o) = ordered.recv() => match o {
                Order::HangUp => st.hang_up().await?,
                Order::Dial { done, .. } if st.call.is_some() => { let _ = done.send(Err(BUSY.into())); }
                Order::Dial { done, .. } if st.renew.is_none() => { let _ = done.send(Err("The phone is still connecting. Try again in a moment.".into())); }
                Order::Dial { to, purpose, studio, done } => st.invite(to, purpose, studio, true, Some(done)).await?,
            }
        }
    }
}

fn orders(core: &Core) -> Result<mpsc::Sender<Order>> {
    core.phone.orders.lock().unwrap().clone().with_context(|| match core.setting("_phone_state")["error"].as_str() {
        Some(e) => format!("the phone is not connected: {e}"),
        None => "the phone is not connected; the user can enter a SIP or Linphone account in Settings, Channels".into(),
    })
}

/// Calls the user, and nobody else, for someone in their studio app. Returns what was said once the call is over.
pub async fn call_owner(core: &Core, name: &str, purpose: &str) -> Result<String> {
    let to = owner(core).context("the user has not set their own SIP address in Settings, Channels")?;
    let (heard, said) = oneshot::channel();
    ring(core, &to, purpose, Some(Studio { name: name.into(), heard })).await?;
    said.await.ok().context("the call was lost")
}

/// Calls someone. Returns when they answer, decline or do not react.
pub async fn dial(core: &Core, to: &str, purpose: &str) -> Result<String> {
    ring(core, to, purpose, None).await
}

async fn ring(core: &Core, to: &str, purpose: &str, studio: Option<Studio>) -> Result<String> {
    let s = core.setting("sip");
    let domain = s["address"].as_str().and_then(|a| a.split_once('@')).map_or("sip.linphone.org", |a| a.1);
    let to = address(to, domain).with_context(|| format!("'{to}' is not a valid SIP address or number"))?;
    if !live::available(core) {
        bail!("calls need a Google Gemini key for the voice");
    }
    let (done, answer) = oneshot::channel();
    orders(core)?.send(Order::Dial { to, purpose: purpose.into(), studio, done }).await.ok().context("the phone is not connected")?;
    match answer.await {
        Ok(Ok(t)) => Ok(t),
        Ok(Err(e)) => bail!("{e}"),
        Err(_) => bail!("the connection to the SIP service was lost"),
    }
}

pub async fn hang_up(core: &Core) -> Result<String> {
    orders(core)?.send(Order::HangUp).await.ok().context("the phone is not connected")?;
    Ok("The call was ended.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::Secrets;
    use base64::Engine;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    #[test]
    fn messages_and_password() {
        let m = parse("SIP/2.0 200 OK\r\nv: SIP/2.0/TLS 1.2.3.4:5;branch=z1;rport=9, SIP/2.0/TCP 5.6.7.8\r\nf: \"Rossi, Anna\" <sip:Anna@casa.it>;tag=ab\r\nRecord-Route: <sip:a;lr>,\r\n <sip:b;lr>", String::new()).unwrap();
        assert_eq!((m.code, m.h["via"].len(), m.h["record-route"].len(), param(&m.h["via"][0], "rport")), (200, 2, 2, Some("9")));
        assert_eq!(person(m.one("from")), ("sip:Anna@casa.it".into(), "ab".into()));
        assert!(parse("GET / HTTP/1.1", String::new()).is_none());
        assert_eq!(address("sip:Giulia@Altro.IT;x=1", "x.it").as_deref(), Some("giulia@altro.it"));
        assert_eq!(address("giulia", "sip.linphone.org").as_deref(), Some("giulia@sip.linphone.org"));
        for bad in ["", "a b", "a@b@c", "a>\r\nTo: x", "x@"] { assert_eq!(address(bad, "x.it"), None, "{bad}"); }
        let d = digest(&["Digest realm=\"testrealm@host.com\", qop=\"auth,auth-int\", nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\", opaque=\"5ccc069c403ebaf9f0171e9517f40e41\"".into()], "GET", "/dir/index.html", "Mufasa", "Circle Of Life", "0a4f113b").unwrap();
        assert!(d.contains("response=\"6629fae49393a05397450978507c4ef1\"") && !d.contains("Circle"));
        let mut b = b"\r\n\r\nSIP/2.0 200 OK\r\nl: 3\r\n\r\nabcSIP/2.0 100".to_vec();
        assert_eq!(frame(&mut b).unwrap().unwrap().body, "abc");
        assert!(frame(&mut b).unwrap().is_none() && b == b"SIP/2.0 100");
    }

    /// A stand-in SIP service and a stand-in Gemini: a stranger's call, the owner's call, and a call that is declined.
    #[tokio::test]
    async fn whole_calls() {
        let d = tempfile::tempdir().unwrap();
        let core = Core::open(&d.path().join("d"), &d.path().join("w"), Secrets::memory()).unwrap();
        let (sip, ai) = (tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(), tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
        let at = sip.local_addr().unwrap().to_string();
        core.secrets.set("provider:gemini", "k").unwrap();
        core.secrets.set("sip", "secret").unwrap();
        core.set_setting("_live_url", &json!(format!("ws://{}", ai.local_addr().unwrap()))).unwrap();
        core.set_setting("sip", &json!({ "enabled": true, "transport": "tcp", "address": format!("bot@{at}"), "owner": "boss" })).unwrap();
        let (setups, mut setup) = mpsc::channel::<String>(4);
        tokio::spawn(async move {
            loop {
                let (s, _) = ai.accept().await.unwrap();
                let setups = setups.clone();
                tokio::spawn(async move {
                    let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
                    while let Some(Ok(m)) = ws.next().await {
                        let Ok(v) = serde_json::from_str::<Value>(m.to_text().unwrap_or("")) else { continue };
                        if v.get("setup").is_some() {
                            setups.send(v.to_string()).await.unwrap();
                            ws.send(Message::text(r#"{"setupComplete":{}}"#)).await.unwrap();
                        } else if v["realtimeInput"]["audioStreamEnd"] == true {
                            ws.send(Message::text(r#"{"serverContent":{"inputTranscription":{"text":"A domani"},"outputTranscription":{"text":"Nessuno sente"},"turnComplete":true}}"#)).await.unwrap();
                        } else if v["realtimeInput"]["text"].is_string() {
                            let tone: Vec<u8> = (0..12000).flat_map(|i| ((9000.0 * (std::f64::consts::TAU * 500.0 * i as f64 / 24000.0).sin()) as i16).to_le_bytes()).collect();
                            let data = base64::engine::general_purpose::STANDARD.encode(tone);
                            ws.send(Message::text(json!({ "serverContent": { "modelTurn": { "parts": [{ "inlineData": { "data": data } }] }, "outputTranscription": { "text": "Pronto" }, "inputTranscription": { "text": "Sono Anna" }, "turnComplete": true } }).to_string())).await.unwrap();
                            ws.send(Message::text(r#"{"toolCall":{"functionCalls":[{"id":"1","name":"end_call","args":{}}]}}"#)).await.unwrap();
                        }
                    }
                });
            }
        });
        tokio::spawn(serve(core.clone()));
        let (s, _) = tokio::time::timeout(Duration::from_secs(5), sip.accept()).await.unwrap().unwrap();
        let (mut r, mut w) = s.into_split();
        let mut buf = Vec::new();
        macro_rules! next { () => { tokio::time::timeout(Duration::from_secs(8), async { loop {
            if let Some(m) = frame(&mut buf).unwrap() { break m; }
            assert!(r.read_buf(&mut buf).await.unwrap() > 0);
        } }).await.unwrap() } }
        macro_rules! say { ($($t:tt)*) => { w.write_all(format!($($t)*).as_bytes()).await.unwrap() } }
        let back = |m: &Msg, line: &str, more: &str| format!("SIP/2.0 {line}\r\nVia: {}\r\nFrom: {}\r\nTo: {};tag=srv\r\nCall-ID: {}\r\nCSeq: {}\r\n{more}Content-Length: 0\r\n\r\n", m.one("via"), m.one("from"), m.one("to"), m.one("call-id"), m.one("cseq"));
        let m = next!();
        assert_eq!(m.method, "REGISTER");
        say!("{}", back(&m, "401 Unauthorized", "WWW-Authenticate: Digest realm=\"r\", nonce=\"n\", algorithm=SHA-256, qop=\"auth\"\r\n"));
        let m = next!();
        assert!(m.one("authorization").contains("SHA-256") && !format!("{m:?}").contains("secret"));
        say!("{}", back(&m, "200 OK", ""));

        for who in ["anna", "boss"] {
            let line = Line::open().await.unwrap();
            let sdp = line.offer("127.0.0.1", true);
            let head = |method: &str, to: &str, n: u8| format!("{method} sip:bot@{at} SIP/2.0\r\nVia: SIP/2.0/TCP 127.0.0.1;branch=z{who}{n}\r\nFrom: <sip:{who}@{at}>;tag=t\r\nTo: {to}\r\nCall-ID: {who}\r\nCSeq: {n} {method}\r\nContact: <sip:{who}@127.0.0.1>\r\n");
            say!("{}Content-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{sdp}", head("INVITE", &format!("<sip:bot@{at}>"), 1), sdp.len());
            assert_eq!((next!().code, next!().code), (100, 180));
            let ok = next!();
            assert_eq!(ok.code, 200);
            say!("{}Content-Length: 0\r\n\r\n", head("ACK", ok.one("to"), 1));
            line.accept(&ok.body, true).unwrap();
            let mut ear = line.heard.subscribe();
            let sound = line.run();
            let s = setup.recv().await.unwrap();
            assert_eq!((s.contains("ask_lunaria"), s.contains("end_call")), (who == "boss", who != "boss"), "only the owner reaches the assistant");
            tokio::time::timeout(Duration::from_secs(5), async { while !ear.recv().await.unwrap().iter().any(|s| *s > 5000) {} }).await.expect("the voice reaches the caller");
            if who == "anna" {
                let bye = next!();
                assert_eq!(bye.method, "BYE", "the assistant hangs up after the goodbye");
                say!("{}", back(&bye, "200 OK", ""));
            } else {
                say!("{}Content-Length: 0\r\n\r\n", head("BYE", ok.one("to"), 2));
                assert_eq!(next!().code, 200);
            }
            sound.abort();
            for _ in 0..40 {
                if core.one("SELECT id FROM comms WHERE external_id=?", &[&who]).unwrap().is_some() { break; }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let body = core.one("SELECT body FROM comms WHERE channel='call' AND external_id=?", &[&who]).unwrap().expect("the conversation is saved");
            assert!(body["body"].as_str().unwrap().contains("Sono Anna") && body["body"].as_str().unwrap().contains("Pronto"), "{body}");
            assert!(body["body"].as_str().unwrap().contains("A domani") == (who == "boss") && !body["body"].as_str().unwrap().contains("Nessuno"), "the last words count: {body}");
            let main = core.q("SELECT id FROM messages WHERE conv='main'", &[]).unwrap().len();
            assert_eq!(main > 0, who == "boss", "a stranger's words stay out of the main conversation");
        }

        let log = core.q("SELECT detail FROM audit WHERE decision='ended' ORDER BY id", &[]).unwrap();
        assert!(log.len() == 2 && log[1]["detail"].as_str().unwrap().starts_with("They hung up."), "the log says who ended each call: {log:?}");

        let c = core.clone();
        let call = tokio::spawn(async move { dial(&c, "carlo", "say hello").await });
        let m = next!();
        assert!(m.method == "INVITE" && m.body.contains("SAVP"));
        say!("{}", back(&m, "486 Busy Here", ""));
        assert_eq!(next!().method, "ACK");
        assert!(call.await.unwrap().unwrap_err().to_string().contains("busy"));
        assert!(status(&core)["call"].is_null() && status(&core)["state"]["ok"] == true);

        // The studio calls the user: no tools in such a call, and what was said comes back, also after the retry without encryption.
        let c = core.clone();
        let call = tokio::spawn(async move { call_owner(&c, "HR di stanza 02", "scegliere il colore").await });
        let m = next!();
        assert!(m.method == "INVITE" && m.one("to").contains("boss@"));
        say!("{}", back(&m, "488 Not Acceptable Here", ""));
        assert_eq!(next!().method, "ACK");
        let m = next!();
        let line = Line::open().await.unwrap();
        let sdp = line.answer(&m.body, "127.0.0.1").unwrap();
        say!("SIP/2.0 200 OK\r\nVia: {}\r\nFrom: {}\r\nTo: {};tag=b\r\nCall-ID: {}\r\nCSeq: {}\r\nContact: <sip:boss@127.0.0.1>\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{sdp}", m.one("via"), m.one("from"), m.one("to"), m.one("call-id"), m.one("cseq"), sdp.len());
        assert_eq!(next!().method, "ACK");
        let sound = line.run();
        let s = setup.recv().await.unwrap();
        assert!(s.contains("HR di stanza 02") && s.contains("scegliere il colore") && s.contains("end_call") && !s.contains("ask_lunaria"), "{s}");
        let bye = next!();
        assert_eq!(bye.method, "BYE");
        say!("{}", back(&bye, "200 OK", ""));
        let said = call.await.unwrap().unwrap();
        assert!(said.contains("Sono Anna") && said.contains("Pronto"), "{said}");
        sound.abort();
    }
}
