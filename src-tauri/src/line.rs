//! The sound of a phone call: RTP packets, encrypted with SRTP when the other side can, in the G.711 formats every phone knows.
// shortcut: telephone quality (8 kHz), until someone needs wideband Opus and its C library.
use aes::cipher::{KeyIvInit, StreamCipher};
use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::Mac;
use std::{collections::{HashMap, VecDeque}, net::{IpAddr, SocketAddr}, sync::{Arc, Mutex}, time::{Duration, Instant}};
use tokio::{net::UdpSocket, sync::{broadcast, watch}};

const SUITE: &str = "AES_CM_128_HMAC_SHA1_80";

// ---------------------------------------------------------------- SRTP, RFC 3711

fn ctr(key: &[u8], iv: &[u8; 16], data: &mut [u8]) {
    ctr::Ctr128BE::<aes::Aes128>::new(key.into(), iv.into()).apply_keystream(data);
}

pub struct Srtp {
    cipher: [u8; 16],
    auth: [u8; 20],
    salt: [u8; 14],
    /// Rollover count and last sequence number of each stream.
    streams: HashMap<u32, (u32, u16)>,
}

impl Srtp {
    pub fn new(key: &[u8; 30]) -> Self {
        let derive = |label: u8, out: &mut [u8]| {
            let mut iv = [0u8; 16];
            iv[..14].copy_from_slice(&key[16..]);
            iv[7] ^= label;
            ctr(&key[..16], &iv, out);
        };
        let mut s = Srtp { cipher: [0; 16], auth: [0; 20], salt: [0; 14], streams: HashMap::new() };
        derive(0, &mut s.cipher);
        derive(1, &mut s.auth);
        derive(2, &mut s.salt);
        s
    }
    fn mac(&self, p: &[u8], roc: u32) -> hmac::Hmac<sha1::Sha1> {
        let mut m = hmac::Hmac::<sha1::Sha1>::new_from_slice(&self.auth).expect("any key length works");
        m.update(p);
        m.update(&roc.to_be_bytes());
        m
    }
    fn crypt(&self, ssrc: u32, roc: u32, seq: u16, body: &mut [u8]) {
        let mut iv = [0u8; 16];
        iv[..14].copy_from_slice(&self.salt);
        let index = [&[0; 4][..], &ssrc.to_be_bytes(), &roc.to_be_bytes(), &seq.to_be_bytes()].concat();
        iv.iter_mut().zip(index).for_each(|(a, b)| *a ^= b);
        ctr(&self.cipher, &iv, body);
    }
    pub fn seal(&mut self, p: &mut Vec<u8>, head: usize) {
        let (seq, ssrc) = ids(p);
        let s = self.streams.entry(ssrc).or_insert((0, seq));
        if seq < s.1 && s.1 - seq > 32768 {
            s.0 += 1;
        }
        s.1 = seq;
        let roc = s.0;
        self.crypt(ssrc, roc, seq, &mut p[head..]);
        let tag = self.mac(p, roc).finalize().into_bytes();
        p.extend_from_slice(&tag[..10]);
    }
    /// False for a packet that was altered or comes from someone else.
    pub fn open(&mut self, p: &mut Vec<u8>, head: usize) -> bool {
        if p.len() < head + 10 {
            return false;
        }
        let tag = p.split_off(p.len() - 10);
        let (seq, ssrc) = ids(p);
        let (roc, last) = self.streams.get(&ssrc).copied().unwrap_or((0, seq));
        let guess = if last < 32768 && seq as i32 - last as i32 > 32768 { roc.checked_sub(1) } else if last >= 32768 && last - 32768 > seq { Some(roc + 1) } else { Some(roc) };
        let Some(g) = guess else { return false };
        if self.mac(p, g).verify_truncated_left(&tag).is_err() {
            return false;
        }
        if self.streams.len() > 15 && !self.streams.contains_key(&ssrc) {
            self.streams.clear();
        }
        if g > roc || seq >= last {
            self.streams.insert(ssrc, (g, seq));
        }
        self.crypt(ssrc, g, seq, &mut p[head..]);
        true
    }
}

fn ids(p: &[u8]) -> (u16, u32) {
    (u16::from_be_bytes([p[2], p[3]]), u32::from_be_bytes([p[8], p[9], p[10], p[11]]))
}

// ---------------------------------------------------------------- G.711

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Law { Mu, A }

impl Law {
    fn decode(self, b: u8) -> i16 {
        let (b, mu) = if self == Law::Mu { (!b, true) } else { (b ^ 0x55, false) };
        let (e, m) = ((b >> 4 & 7) as i32, (b & 15) as i32);
        let v = if mu { (((m << 3) + 132) << e) - 132 } else if e == 0 { (m << 4) + 8 } else { ((m << 4) + 264) << (e - 1) };
        // The sign bit means the opposite in the two formats.
        (if (b & 128 != 0) == mu { -v } else { v }) as i16
    }
    fn encode(self, s: i16) -> u8 {
        if self == Law::Mu {
            let (sign, v) = (if s < 0 { 128 } else { 0 }, (s as i32).abs().min(32635) + 132);
            let e = 31 - v.leading_zeros() as i32 - 7;
            !((sign | e << 4 | (v >> (e + 3) & 15)) as u8)
        } else {
            let (sign, v) = if s >= 0 { (128, s as i32) } else { (0, -(s as i32) - 1) };
            let e = if v < 256 { 0 } else { 31 - v.leading_zeros() as i32 - 7 };
            (sign | e << 4 | (v >> if e > 0 { e + 3 } else { 4 } & 15)) as u8 ^ 0x55
        }
    }
}

// ---------------------------------------------------------------- SDP

#[derive(Clone, Debug, PartialEq)]
pub struct Remote {
    at: Option<SocketAddr>,
    pt: u8,
    law: Law,
    key: Option<[u8; 30]>,
    crypto_tag: u32,
    profile: String,
}

pub fn read_sdp(t: &str) -> Result<Remote> {
    let (mut ip, mut media, mut map, mut key) = (None, None::<(u16, String, Vec<u8>)>, HashMap::new(), None);
    for l in t.lines().map(str::trim) {
        if let Some(v) = l.strip_prefix("m=") {
            if media.is_some() {
                break;
            }
            let p: Vec<&str> = v.split(' ').collect();
            if p.len() > 3 && p[0] == "audio" && p[1] != "0" {
                media = Some((p[1].parse()?, p[2].into(), p[3..].iter().filter_map(|x| x.parse().ok()).collect()));
            }
        } else if let Some(v) = l.strip_prefix("c=") {
            ip = v.split(' ').nth(2).and_then(|x| x.split('/').next()).and_then(|x| x.parse::<IpAddr>().ok());
        } else if let (Some(v), true) = (l.strip_prefix("a=rtpmap:"), media.is_some()) {
            if let Some((n, name)) = v.split_once(' ') {
                map.insert(n.parse::<u8>().unwrap_or(255), name.to_lowercase());
            }
        } else if let (Some(v), None, true) = (l.strip_prefix("a=crypto:"), key, media.is_some()) {
            let p: Vec<&str> = v.split_whitespace().collect();
            if let [n, SUITE, k, ..] = p[..] {
                let k = k.strip_prefix("inline:").unwrap_or("").split('|').next().unwrap_or("");
                key = STANDARD.decode(k).ok().and_then(|k| <[u8; 30]>::try_from(k).ok()).map(|k| (n.parse().unwrap_or(1), k));
            }
        }
    }
    let (port, profile, pts) = media.context("the other phone offers no sound")?;
    let (pt, law) = pts.iter().find_map(|p| match map.get(p).map(String::as_str) {
        Some(n) if n.starts_with("pcmu/8000") => Some((*p, Law::Mu)),
        Some(n) if n.starts_with("pcma/8000") => Some((*p, Law::A)),
        None if *p == 0 => Some((0, Law::Mu)),
        None if *p == 8 => Some((8, Law::A)),
        _ => None,
    }).context("the two phones share no sound format")?;
    if profile.contains("SAVP") && key.is_none() {
        bail!("the two phones share no encryption");
    }
    let at = ip.filter(|i| !i.is_unspecified()).map(|i| SocketAddr::new(i, port));
    Ok(Remote { at, pt, law, crypto_tag: key.map_or(1, |k| k.0), key: key.map(|k| k.1), profile })
}

fn private(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(i) if i.is_private() || i.is_loopback() || i.is_link_local() || (i.octets()[0] == 100 && i.octets()[1] & 0xC0 == 64))
}

// ---------------------------------------------------------------- the line

/// What reached this computer during a call, to explain a silent line.
#[derive(Clone, Copy)]
pub struct Seen {
    pub last: Instant,
    pub sent: u32,
    pub got: u32,
    pub heard: u32,
    /// Could not be decrypted.
    pub locked: u32,
}

pub struct Line {
    pub seen: Mutex<Seen>,
    sock: Arc<UdpSocket>,
    port: u16,
    key: [u8; 30],
    id: u32,
    remote: watch::Sender<Option<Remote>>,
    /// What the other side says, 16 kHz.
    pub heard: broadcast::Sender<Arc<Vec<i16>>>,
    /// What is still to be said, 8 kHz.
    pub play: Arc<Mutex<VecDeque<i16>>>,
}

impl Line {
    pub async fn open() -> Result<Arc<Self>> {
        for _ in 0..40 {
            // RTP wants an even port.
            let port = 20000 + 2 * rand::random_range(0..20000u16);
            if let Ok(s) = UdpSocket::bind(("0.0.0.0", port)).await {
                return Ok(Arc::new(Line { seen: Mutex::new(Seen { last: Instant::now(), sent: 0, got: 0, heard: 0, locked: 0 }), sock: Arc::new(s), port, key: rand::random::<[u8; 32]>()[..30].try_into()?, id: rand::random(), remote: watch::channel(None).0, heard: broadcast::channel(256).0, play: Default::default() }));
            }
        }
        bail!("no free port for the sound")
    }
    fn sdp(&self, ip: &str, formats: &[(u8, Law)], profile: &str, crypto: Option<u32>) -> String {
        let list: Vec<String> = formats.iter().map(|f| f.0.to_string()).collect();
        let maps: String = formats.iter().map(|(p, l)| format!("a=rtpmap:{p} {}/8000\r\n", if *l == Law::Mu { "PCMU" } else { "PCMA" })).collect();
        let crypto = crypto.map(|n| format!("a=crypto:{n} {SUITE} inline:{}\r\n", STANDARD.encode(self.key))).unwrap_or_default();
        format!("v=0\r\no=- {} {} IN IP4 {ip}\r\ns=-\r\nc=IN IP4 {ip}\r\nt=0 0\r\nm=audio {} {profile} {}\r\n{maps}{crypto}a=ptime:20\r\na=sendrecv\r\n", self.id, crate::core::now(), self.port, list.join(" "))
    }
    pub fn offer(&self, ip: &str, secure: bool) -> String {
        self.sdp(ip, &[(0, Law::Mu), (8, Law::A)], if secure { "RTP/SAVP" } else { "RTP/AVP" }, secure.then_some(1))
    }
    /// The other side answered my offer.
    pub fn accept(&self, sdp: &str, secure: bool) -> Result<()> {
        let r = read_sdp(sdp)?;
        if secure && r.key.is_none() {
            bail!("the other phone refused encryption");
        }
        self.remote.send_replace(Some(r));
        Ok(())
    }
    /// The other side offers, also in the middle of a call; an empty offer asks what is in use.
    pub fn answer(&self, sdp: &str, ip: &str) -> Result<String> {
        if sdp.trim().is_empty() {
            return Ok(self.offer(ip, self.remote.borrow().as_ref().is_none_or(|r| r.key.is_some())));
        }
        let r = read_sdp(sdp)?;
        let s = self.sdp(ip, &[(r.pt, r.law)], &r.profile, r.key.map(|_| r.crypto_tag));
        self.remote.send_replace(Some(r));
        Ok(s)
    }
    /// Carries the sound until the returned task is aborted.
    pub fn run(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let l = self.clone();
        tokio::spawn(async move { l.carry().await })
    }
    async fn carry(&self) {
        let mut watch = self.remote.subscribe();
        let (mut out, mut inn) = (Srtp::new(&self.key), None::<([u8; 30], Srtp)>);
        let (mut seq, mut ts, ssrc): (u16, u32, u32) = (rand::random::<u16>() >> 1, rand::random::<u32>() >> 1, rand::random());
        let (mut learned, mut expect, mut before, mut last) = (None::<SocketAddr>, None::<(u32, u16)>, 0i16, Instant::now());
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        let mut buf = vec![0u8; 2048];
        loop {
            tokio::select! {
                _ = tick.tick() => {
                    if watch.has_changed().unwrap_or(false) {
                        learned = None;
                    }
                    let Some(r) = watch.borrow_and_update().clone() else { continue };
                    // A packet every 20 ms, also of silence, keeps the way through the router open.
                    let pcm: Vec<i16> = { let mut q = self.play.lock().unwrap(); (0..160).map(|_| q.pop_front().unwrap_or(0)).collect() };
                    (seq, ts) = (seq.wrapping_add(1), ts.wrapping_add(160));
                    let mut p = [&[128, r.pt][..], &seq.to_be_bytes(), &ts.to_be_bytes(), &ssrc.to_be_bytes()].concat();
                    p.extend(pcm.iter().map(|s| r.law.encode(*s)));
                    if r.key.is_some() {
                        out.seal(&mut p, 12);
                    }
                    if let Some(to) = learned.or(r.at).filter(|_| r.at.is_some()) {
                        if self.sock.send_to(&p, to).await.is_ok() {
                            self.seen.lock().unwrap().sent += 1;
                        }
                    }
                    // Many phones send nothing while nobody speaks, but the listener needs silence to know that a sentence ended.
                    if last.elapsed() > Duration::from_millis(160) {
                        let _ = self.heard.send(Arc::new(vec![0; 320]));
                    }
                }
                got = self.sock.recv_from(&mut buf) => {
                    let Ok((n, from)) = got else { continue };
                    let Some(r) = self.remote.borrow().clone() else { continue };
                    let mut p = buf[..n].to_vec();
                    self.seen.lock().unwrap().got += 1;
                    if n < 13 || p[0] >> 6 != 2 || p[1] & 127 != r.pt {
                        continue;
                    }
                    let mut head = 12 + 4 * (p[0] & 15) as usize;
                    if p[0] & 16 != 0 {
                        if n < head + 4 { continue; }
                        head += 4 + 4 * u16::from_be_bytes([p[head + 2], p[head + 3]]) as usize;
                    }
                    if n <= head { continue; }
                    match r.key {
                        Some(k) => {
                            if inn.as_ref().is_none_or(|i| i.0 != k) {
                                inn = Some((k, Srtp::new(&k)));
                            }
                            if !inn.as_mut().is_some_and(|i| i.1.open(&mut p, head)) { self.seen.lock().unwrap().locked += 1; continue; }
                        }
                        // Without encryption only the announced address counts, unless a router hides it.
                        None => if !learned.map_or(r.at.is_none_or(|a| a.ip() == from.ip() || private(a.ip())), |l| l.ip() == from.ip()) { continue; }
                    }
                    let (n, stream) = ids(&p);
                    if expect.is_some_and(|(s, e)| s == stream && (n.wrapping_sub(e) as i16) < 0) { continue; }
                    expect = Some((stream, n.wrapping_add(1)));
                    learned = Some(from);
                    last = Instant::now();
                    { let mut s = self.seen.lock().unwrap(); (s.last, s.heard) = (last, s.heard + 1); }
                    let pad = if p[0] & 32 != 0 { p.last().copied().unwrap_or(0) as usize } else { 0 };
                    let body = &p[head..p.len().saturating_sub(pad).max(head)];
                    let pcm = body.iter().flat_map(|b| { let s = r.law.decode(*b); let mid = ((before as i32 + s as i32) / 2) as i16; before = s; [mid, s] }).collect();
                    let _ = self.heard.send(Arc::new(pcm));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn srtp_matches_the_standard() {
        let key: [u8; 30] = hex("E1F97A0D3E018BE0D64FA32C06DE41390EC675AD498AFEEBB6960B3AABE6").try_into().unwrap();
        let s = Srtp::new(&key);
        assert_eq!((s.cipher.to_vec(), s.salt.to_vec(), s.auth.to_vec()), (hex("C61E7A93744F39EE10734AFE3FF7A087"), hex("30CBBC08863D8C85D49DB34A9AE1"), hex("CEBE321F6FF7716B6FD4AB49AF256A156D38BAA4")));
        let (mut a, mut b) = (Srtp::new(&key), Srtp::new(&key));
        // The sequence number wraps around, which both sides must count.
        for n in [65534u16, 65535, 0, 1] {
            let plain = [&[128, 0][..], &n.to_be_bytes(), &[0; 4], &[0, 0, 0, 9], b"voice"].concat();
            let mut p = plain.clone();
            a.seal(&mut p, 12);
            assert!(!p.ends_with(b"voice") && p[12..17] != *b"voice");
            let mut bad = p.clone();
            bad[13] ^= 1;
            assert!(!b.open(&mut bad, 12));
            assert!(b.open(&mut p, 12) && p == plain);
        }
        assert_eq!(a.streams[&9].0, 1);
    }

    #[test]
    fn g711_matches_the_standard() {
        assert_eq!((Law::Mu.encode(0), Law::Mu.decode(0), Law::Mu.decode(0x80), Law::A.encode(0), Law::A.decode(0xAA), Law::A.decode(0x2A)), (0xFF, -32124, 32124, 0xD5, 32256, -32256));
        for l in [Law::Mu, Law::A] {
            for s in (-32768..32768).step_by(37) {
                let d = (l.decode(l.encode(s as i16)) as i32 - s).abs();
                assert!(d <= 16.max(s.abs() / 20), "{l:?} {s} {d}");
            }
        }
    }

    #[tokio::test]
    async fn voice_arrives_encrypted_and_plain() {
        for secure in [true, false] {
            let (a, b) = (Line::open().await.unwrap(), Line::open().await.unwrap());
            let offer = a.offer("127.0.0.1", secure);
            a.accept(&b.answer(&offer, "127.0.0.1").unwrap(), secure).unwrap();
            let mut ear = b.heard.subscribe();
            let tasks = [a.run(), b.run()];
            a.play.lock().unwrap().extend((0..8000).map(|i| (9000.0 * (std::f64::consts::TAU * 500.0 * i as f64 / 8000.0).sin()) as i16));
            let mut pcm = Vec::new();
            while pcm.len() < 12000 {
                let c = tokio::time::timeout(Duration::from_secs(3), ear.recv()).await.unwrap().unwrap();
                if !pcm.is_empty() || c.iter().any(|s| s.abs() > 3000) { pcm.extend_from_slice(&c); }
            }
            let crossings = pcm.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
            assert!((350..=400).contains(&crossings), "500 Hz for 0.75 s, secure {secure}: {crossings}");
            tasks.iter().for_each(|t| t.abort());
        }
        assert!(read_sdp("v=0\r\nm=audio 4000 RTP/SAVP 0\r\na=crypto:1 AEAD_AES_128_GCM inline:zz").is_err());
        assert!(Line::open().await.unwrap().accept("v=0\r\nc=IN IP4 1.2.3.4\r\nm=audio 4000 RTP/AVP 0", true).is_err(), "encryption cannot be taken away unnoticed");
    }
}
