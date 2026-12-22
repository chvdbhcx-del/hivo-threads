//! How an account goes online: straight, through a proxy (SOCKS5 or HTTP, with or without a login) or
//! through a WireGuard tunnel (wg.rs). Set for the whole app and, if needed, differently per account.
//!
//! A browser that must not go straight gets a *lane*: a SOCKS5 server of ours on 127.0.0.1 with a port
//! that stays the same for the whole run of the app. The browser takes that port as its proxy once,
//! when it starts; what is behind the lane (straight, a proxy, a tunnel) can change at any time.
//! Lanes: one per account that has a browser of its own, and `APP_LANE` for the shared browser when
//! the whole app goes through a proxy. Lanes with the same proxy or tunnel share it: one WireGuard key
//! can only have one tunnel at a time.
//!
//! WebView2 (Chromium) cannot log in to a proxy by itself; the lane does it for the browser. Host
//! names go to the proxy or into the tunnel as names, so DNS does not leak. When nothing is behind a
//! lane (the tunnel failed), it refuses every connection: the account stays offline rather than
//! going online straight.
//!
//! The proxy client (SOCKS5 with login, HTTP CONNECT) follows Hovi Space's relay.rs.

use std::{
    collections::HashMap,
    future::Future,
    net::{IpAddr, Ipv4Addr},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

use crate::wg;
use crate::LockExt;

/// The lane of the shared browser (accounts that follow the app's setting).
pub const APP_LANE: &str = "app";
/// A check opens this site.
const CHECK_HOST: &str = "www.threads.com";
/// The server of photos, videos and the pages' own scripts, checked as well.
const MEDIA_HOST: &str = "static.cdninstagram.com";
/// One step with a proxy (connect, log in, open) may take this long.
const STEP: Duration = Duration::from_secs(20);

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Net {
    /// straight to the network
    Direct,
    /// `socks5://login:password@host:port`, `http://…`, `host:port:login:password`
    Proxy { url: String },
    /// a wg-quick `.conf`
    Wg { conf: String },
}

/// What our pages see of a network setting: never a password or a key.
#[derive(Clone, Serialize, PartialEq, Debug)]
pub struct View {
    pub kind: &'static str,
    /// the proxy without its login, or the WireGuard server
    pub label: String,
    /// a proxy with a login
    pub login: bool,
}

impl Net {
    pub fn is_direct(&self) -> bool {
        matches!(self, Net::Direct)
    }

    /// Checks the setting and writes it the one way it is kept.
    pub fn normalized(self) -> Result<Net, String> {
        Ok(match self {
            Net::Direct => Net::Direct,
            Net::Proxy { url } => Net::Proxy {
                url: parse_proxy(&url)?.to_url(),
            },
            Net::Wg { conf } => {
                let conf = conf.trim().to_string();
                wg::parse(&conf)?;
                Net::Wg { conf }
            }
        })
    }

    pub fn view(&self) -> View {
        match self {
            Net::Direct => View {
                kind: "direct",
                label: String::new(),
                login: false,
            },
            Net::Proxy { url } => match parse_proxy(url) {
                Ok(p) => View {
                    kind: "proxy",
                    label: p.shown(),
                    login: p.auth.is_some(),
                },
                Err(_) => View {
                    kind: "proxy",
                    label: "?".into(),
                    login: false,
                },
            },
            Net::Wg { conf } => View {
                kind: "wg",
                label: wg::parse(conf)
                    .map(|c| c.summary().endpoint)
                    .unwrap_or_else(|_| "?".into()),
                login: false,
            },
        }
    }
}

// ---------- proxies ----------

#[derive(Clone, PartialEq, Debug)]
pub struct Proxy {
    http: bool,
    host: String,
    port: u16,
    auth: Option<(String, String)>,
}

impl Proxy {
    fn to_url(&self) -> String {
        let scheme = if self.http { "http" } else { "socks5" };
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        match &self.auth {
            Some((u, p)) => format!("{scheme}://{}:{}@{host}:{}", enc(u), enc(p), self.port),
            None => format!("{scheme}://{host}:{}", self.port),
        }
    }

    /// For showing: without the login and password.
    fn shown(&self) -> String {
        let scheme = if self.http { "http" } else { "socks5" };
        format!("{scheme}://{}:{}", self.host, self.port)
    }
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn dec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
        {
            let hex = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
            out.push(hex(b[i + 1]) << 4 | hex(b[i + 2]));
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads a proxy as people get it from proxy shops. The text is never repeated in an error: it may
/// hold a password.
pub fn parse_proxy(s: &str) -> Result<Proxy, String> {
    let s = s.trim();
    let (scheme, rest) = s.split_once("://").unwrap_or(("socks5", s));
    let http = match scheme.to_ascii_lowercase().as_str() {
        "socks5" | "socks5h" | "socks" => false,
        "http" => true,
        "https" => return Err("HTTPS-прокси (с шифрованием до прокси) не поддерживается: укажите http:// или socks5://".into()),
        _ => return Err("Прокси должен быть socks5:// или http://".into()),
    };
    let rest = rest.trim_end_matches('/');
    let (auth, hostport) = match rest.rsplit_once('@') {
        Some((a, hp)) => {
            let (u, p) = a.split_once(':').unwrap_or((a, ""));
            (Some((dec(u), dec(p))), hp.to_string())
        }
        None => {
            // host:port:login:password
            let parts: Vec<&str> = rest.split(':').collect();
            if parts.len() == 4 && parts[1].parse::<u16>().is_ok() {
                (
                    Some((parts[2].to_string(), parts[3].to_string())),
                    format!("{}:{}", parts[0], parts[1]),
                )
            } else {
                (None, rest.to_string())
            }
        }
    };
    let bad = || "Не понял адрес прокси. Пример: socks5://логин:пароль@1.2.3.4:1080".to_string();
    let (host, port) = if let Some(v6) = hostport.strip_prefix('[') {
        let (h, p) = v6.split_once("]:").ok_or_else(bad)?;
        (h.to_string(), p)
    } else {
        let (h, p) = hostport.rsplit_once(':').ok_or_else(|| {
            "Укажите прокси как хост:порт, например socks5://1.2.3.4:1080".to_string()
        })?;
        (h.to_string(), p)
    };
    let port: u16 = port.parse().map_err(|_| bad())?;
    if host.is_empty() || port == 0 || host.chars().any(|c| c.is_whitespace() || c == '/') {
        return Err(bad());
    }
    let auth = auth.filter(|(u, p)| !u.is_empty() || !p.is_empty());
    Ok(Proxy {
        http,
        host,
        port,
        auth,
    })
}

/// Why a connection through the proxy failed, in words for the settings page.
#[derive(Debug, PartialEq)]
pub enum ProxyFail {
    Unreachable,
    Timeout,
    Auth,
    Method,
    Refused(String),
    Garbled,
}

impl ProxyFail {
    pub fn text(&self) -> String {
        match self {
            ProxyFail::Unreachable => "Прокси не отвечает: проверьте адрес и порт".into(),
            ProxyFail::Timeout => "Прокси не ответил за 20 секунд".into(),
            ProxyFail::Auth => "Прокси не принял логин или пароль".into(),
            ProxyFail::Method => "Прокси не принимает вход по логину и паролю: возможно, это не SOCKS5, а HTTP-прокси, или наоборот".into(),
            ProxyFail::Refused(why) => format!("Прокси не открыл соединение с {CHECK_HOST} ({why})"),
            ProxyFail::Garbled => "Прокси ответил непонятно: возможно, указан не тот тип (socks5:// или http://)".into(),
        }
    }
}

impl From<std::io::Error> for ProxyFail {
    fn from(_: std::io::Error) -> ProxyFail {
        ProxyFail::Garbled
    }
}

async fn step<T>(f: impl Future<Output = Result<T, ProxyFail>>) -> Result<T, ProxyFail> {
    timeout(STEP, f).await.map_err(|_| ProxyFail::Timeout)?
}

/// Opens host:port through the proxy, logging in when it has a login.
async fn proxy_open(p: &Proxy, host: &str, port: u16) -> Result<TcpStream, ProxyFail> {
    let mut s = match timeout(STEP, TcpStream::connect((p.host.as_str(), p.port))).await {
        Err(_) => return Err(ProxyFail::Timeout),
        Ok(Err(_)) => return Err(ProxyFail::Unreachable),
        Ok(Ok(s)) => s,
    };
    let _ = s.set_nodelay(true);
    let (user, pass) = p.auth.clone().unwrap_or_default();
    if p.http {
        step(http_connect(&mut s, &user, &pass, host, port)).await?;
    } else {
        step(socks_connect(&mut s, &user, &pass, host, port)).await?;
    }
    Ok(s)
}

async fn read_addr<S: AsyncRead + Unpin>(s: &mut S, atyp: u8) -> Result<(), ProxyFail> {
    let n = match atyp {
        1 => 4,
        4 => 16,
        3 => s.read_u8().await? as usize,
        _ => return Err(ProxyFail::Garbled),
    };
    let mut b = vec![0u8; n];
    s.read_exact(&mut b).await?;
    Ok(())
}

/// The client side of SOCKS5 with a login and password (RFC 1928, 1929).
async fn socks_connect<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    user: &str,
    pass: &str,
    host: &str,
    port: u16,
) -> Result<(), ProxyFail> {
    let login = !user.is_empty() || !pass.is_empty();
    if login {
        s.write_all(&[5, 2, 0, 2]).await?;
    } else {
        s.write_all(&[5, 1, 0]).await?;
    }
    let mut pick = [0u8; 2];
    s.read_exact(&mut pick).await?;
    if pick[0] != 5 {
        return Err(ProxyFail::Garbled);
    }
    match pick[1] {
        0 => {}
        2 if login => {
            if user.len() > 255 || pass.len() > 255 {
                return Err(ProxyFail::Auth);
            }
            let mut msg = vec![1, user.len() as u8];
            msg.extend_from_slice(user.as_bytes());
            msg.push(pass.len() as u8);
            msg.extend_from_slice(pass.as_bytes());
            s.write_all(&msg).await?;
            let mut ok = [0u8; 2];
            s.read_exact(&mut ok).await?;
            if ok[1] != 0 {
                return Err(ProxyFail::Auth);
            }
        }
        0xff if login => return Err(ProxyFail::Auth),
        _ => return Err(ProxyFail::Method),
    }
    let mut req = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            req.push(1);
            req.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            req.push(4);
            req.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            if host.len() > 255 {
                return Err(ProxyFail::Garbled);
            }
            req.push(3);
            req.push(host.len() as u8);
            req.extend_from_slice(host.as_bytes());
        }
    }
    req.extend_from_slice(&port.to_be_bytes());
    s.write_all(&req).await?;
    let mut rep = [0u8; 4];
    s.read_exact(&mut rep).await?;
    if rep[0] != 5 {
        return Err(ProxyFail::Garbled);
    }
    if rep[1] != 0 {
        let why = match rep[1] {
            2 => "запрещено правилами прокси",
            3 => "сеть недоступна",
            4 => "сервер недоступен",
            5 => "соединение отклонено",
            6 => "истекло время",
            _ => "ошибка прокси",
        };
        return Err(ProxyFail::Refused(why.into()));
    }
    read_addr(s, rep[3]).await?;
    s.read_u16().await?;
    Ok(())
}

/// The client side of an HTTP CONNECT with Basic authorization.
async fn http_connect<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    user: &str,
    pass: &str,
    host: &str,
    port: u16,
) -> Result<(), ProxyFail> {
    use base64::Engine as _;
    // the address goes into the request line: nothing that could end it or add a header
    if host.is_empty() || host.chars().any(|c| c.is_ascii_control() || c == ' ') {
        return Err(ProxyFail::Garbled);
    }
    let target = if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };
    let mut req = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
    if !user.is_empty() || !pass.is_empty() {
        let b = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
        req.push_str(&format!("Proxy-Authorization: Basic {b}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).await?;
    // the answer's head byte by byte, so nothing of the tunnel after it is read here
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 16 * 1024 {
            return Err(ProxyFail::Garbled);
        }
        head.push(s.read_u8().await?);
    }
    let line = String::from_utf8_lossy(&head);
    let mut parts = line.split_whitespace();
    let (Some(version), Some(code)) = (parts.next(), parts.next()) else {
        return Err(ProxyFail::Garbled);
    };
    if !version.starts_with("HTTP/") {
        return Err(ProxyFail::Garbled);
    }
    match code {
        c if c.starts_with('2') => Ok(()),
        "407" => Err(ProxyFail::Auth),
        c => Err(ProxyFail::Refused(format!("ответ {c}"))),
    }
}

// ---------- what is behind a lane ----------

#[derive(Clone)]
enum Up {
    Direct,
    Proxy(Proxy),
    Wg(wg::Stack),
}

impl Up {
    fn shut(&self) {
        if let Up::Wg(s) = self {
            s.shut();
        }
    }
}

struct Lane {
    port: u16,
    /// the key of its upstream in `Lanes::ups`
    key: Option<String>,
    slot: Arc<Mutex<Option<Up>>>,
    /// Bumped when what is behind the lane changes: open connections through the old upstream
    /// close, so the browser cannot keep using the old IP over a connection it already had.
    cut: tokio::sync::watch::Sender<u64>,
}

#[derive(Default)]
struct Lanes {
    lanes: HashMap<String, Lane>,
    /// one upstream per setting, shared by the lanes that use it
    ups: HashMap<String, Up>,
}

fn lanes() -> &'static Mutex<Lanes> {
    static L: OnceLock<Mutex<Lanes>> = OnceLock::new();
    L.get_or_init(Default::default)
}

fn key_of(net: &Net) -> String {
    serde_json::to_string(net).unwrap_or_default()
}

/// Puts `net` behind the lane (`None` = nothing: the lane refuses) and returns the lane's port.
/// The lane is made on first use, on 127.0.0.1.
pub fn set_lane(rt: &tokio::runtime::Handle, lane: &str, net: Option<&Net>) -> Result<u16, String> {
    let mut all = lanes().lock_ok();
    let key = net.map(key_of);
    let up = match net {
        None => None,
        Some(n) => {
            let k = key.clone().unwrap_or_default();
            if let Some(up) = all.ups.get(&k) {
                Some(up.clone())
            } else {
                let up = match n {
                    Net::Direct => Up::Direct,
                    Net::Proxy { url } => Up::Proxy(parse_proxy(url)?),
                    Net::Wg { conf } => Up::Wg(wg::Stack::start(rt, wg::parse(conf)?)),
                };
                all.ups.insert(k, up.clone());
                Some(up)
            }
        }
    };
    let port = if let Some(l) = all.lanes.get_mut(lane) {
        if l.key != key {
            *l.slot.lock_ok() = up;
            l.key = key;
            l.cut.send_modify(|g| *g += 1);
        }
        l.port
    } else {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|e| format!("Не удалось открыть локальный порт для прокси: {e}"))?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let slot = Arc::new(Mutex::new(up));
        let s2 = slot.clone();
        let (cut, cut_rx) = tokio::sync::watch::channel(0u64);
        rt.spawn(async move {
            let Ok(listener) = TcpListener::from_std(listener) else {
                return;
            };
            loop {
                let Ok((c, from)) = listener.accept().await else {
                    continue;
                };
                // the port is on 127.0.0.1 only; a connection from elsewhere is not ours
                if !from.ip().is_loopback() {
                    continue;
                }
                let up = s2.lock_ok().clone();
                let mut cut = cut_rx.clone();
                cut.borrow_and_update();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = serve(c, up) => {}
                        _ = cut.changed() => {}
                    }
                });
            }
        });
        all.lanes.insert(
            lane.to_string(),
            Lane {
                port,
                key,
                slot,
                cut,
            },
        );
        port
    };
    // upstreams no lane uses any more: a tunnel nobody uses is closed
    let used: Vec<String> = all.lanes.values().filter_map(|l| l.key.clone()).collect();
    all.ups.retain(|k, up| {
        let keep = used.contains(k);
        if !keep {
            up.shut();
        }
        keep
    });
    Ok(port)
}

/// The tunnel state behind a lane (WireGuard only; `None` for anything else).
pub fn lane_status(lane: &str) -> Option<wg::Status> {
    let slot = lanes().lock_ok().lanes.get(lane)?.slot.clone();
    let up = slot.lock_ok().clone();
    match up? {
        Up::Wg(s) => Some(s.status.lock_ok().clone()),
        _ => None,
    }
}

// ---------- the browser's side: SOCKS5 on 127.0.0.1 ----------

async fn serve(mut c: TcpStream, up: Option<Up>) {
    let _ = c.set_nodelay(true);
    let Some((target, port)) = socks_accept(&mut c).await else {
        return;
    };
    const FAIL: [u8; 10] = [5, 1, 0, 1, 0, 0, 0, 0, 0, 0];
    const OK: [u8; 10] = [5, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    match up {
        None => {
            let _ = c.write_all(&FAIL).await;
        }
        Some(Up::Direct) => {
            let host = match &target {
                wg::Target::Ip(ip) => ip.to_string(),
                wg::Target::Host(h) => h.clone(),
            };
            match timeout(STEP, TcpStream::connect((host.as_str(), port))).await {
                Ok(Ok(mut u)) => {
                    let _ = u.set_nodelay(true);
                    if c.write_all(&OK).await.is_ok() {
                        let _ = tokio::io::copy_bidirectional(&mut c, &mut u).await;
                    }
                }
                _ => {
                    let _ = c.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await;
                }
            }
        }
        Some(Up::Proxy(p)) => {
            let host = match &target {
                wg::Target::Ip(ip) => ip.to_string(),
                wg::Target::Host(h) => h.clone(),
            };
            match proxy_open(&p, &host, port).await {
                Ok(mut u) => {
                    if c.write_all(&OK).await.is_ok() {
                        let _ = tokio::io::copy_bidirectional(&mut c, &mut u).await;
                    }
                }
                Err(_) => {
                    let _ = c.write_all(&FAIL).await;
                }
            }
        }
        Some(Up::Wg(stack)) => wg_pump(c, stack, target, port).await,
    }
}

/// Reads the browser's SOCKS5 greeting and CONNECT request.
async fn socks_accept(c: &mut TcpStream) -> Option<(wg::Target, u16)> {
    let mut head = [0u8; 2];
    c.read_exact(&mut head).await.ok()?;
    if head[0] != 5 {
        return None;
    }
    let mut methods = vec![0u8; head[1] as usize];
    c.read_exact(&mut methods).await.ok()?;
    if !methods.contains(&0) {
        let _ = c.write_all(&[5, 0xff]).await;
        return None;
    }
    c.write_all(&[5, 0]).await.ok()?;
    let mut req = [0u8; 4];
    c.read_exact(&mut req).await.ok()?;
    if req[0] != 5 {
        return None;
    }
    let target = match req[3] {
        1 => {
            let mut a = [0u8; 4];
            c.read_exact(&mut a).await.ok()?;
            wg::Target::Ip(IpAddr::from(a))
        }
        4 => {
            let mut a = [0u8; 16];
            c.read_exact(&mut a).await.ok()?;
            wg::Target::Ip(IpAddr::from(a))
        }
        3 => {
            let n = c.read_u8().await.ok()?;
            let mut name = vec![0u8; n as usize];
            c.read_exact(&mut name).await.ok()?;
            wg::Target::Host(String::from_utf8_lossy(&name).into_owned())
        }
        _ => return None,
    };
    let port = c.read_u16().await.ok()?;
    // only CONNECT (TCP): calls use TCP too (TURN over TCP), see main.rs
    if req[1] != 1 {
        let _ = c.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await;
        return None;
    }
    Some((target, port))
}

async fn wg_pump(mut c: TcpStream, stack: wg::Stack, target: wg::Target, port: u16) {
    let opened = timeout(
        wg::CONNECT_TIMEOUT + wg::DNS_TIMEOUT,
        stack.open(target, port),
    )
    .await
    .unwrap_or(Err(wg::Fail::Connect));
    let wg::Opened {
        to_net,
        mut from_net,
    } = match opened {
        Ok(o) => o,
        Err(f) => {
            let code = match f {
                wg::Fail::Dns => 4,
                wg::Fail::Connect => 5,
                wg::Fail::Down => 1,
            };
            let _ = c.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await;
            return;
        }
    };
    if c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.is_err() {
        return;
    }
    let wake = stack.wake.clone();
    let (mut rd, mut wr) = c.into_split();
    let w1 = wake.clone();
    let up = async move {
        let mut buf = vec![0u8; wg::CHUNK];
        loop {
            match rd.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if to_net.send(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                    w1.notify_one();
                }
            }
        }
        drop(to_net);
        w1.notify_one();
    };
    let down = async move {
        while let Some(v) = from_net.recv().await {
            // room again in the channel: the stack may hand over more
            wake.notify_one();
            if wr.write_all(&v).await.is_err() {
                break;
            }
        }
        let _ = wr.shutdown().await;
        wake.notify_one();
    };
    tokio::join!(up, down);
}

/// Tries a setting before it is saved: how long it takes to open www.threads.com through it, in ms.
pub async fn check(net: Net) -> Result<u64, String> {
    match net.normalized()? {
        Net::Direct => Ok(0),
        Net::Proxy { url } => {
            let p = parse_proxy(&url)?;
            let t0 = Instant::now();
            let ms = proxy_open(&p, CHECK_HOST, 443)
                .await
                .map(|_| t0.elapsed().as_millis() as u64)
                .map_err(|e| e.text())?;
            // photos, videos and the pages' scripts come from Instagram's CDN: a proxy that opens
            // the page but not them gives chats without pictures and files that never load
            proxy_open(&p, MEDIA_HOST, 443).await.map_err(|_| {
                format!("Прокси открывает {CHECK_HOST}, но не пускает к серверу Instagram ({MEDIA_HOST}): страницы, фото и видео не загрузятся.")
            })?;
            Ok(ms)
        }
        Net::Wg { conf } => wg::check(wg::parse(&conf)?).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn proxies_as_shops_give_them() {
        let p = parse_proxy("1.2.3.4:1080").unwrap();
        assert_eq!(p.to_url(), "socks5://1.2.3.4:1080");
        let p = parse_proxy("http://u:p%40s@h.example:8080").unwrap();
        assert_eq!(p.auth, Some(("u".into(), "p@s".into())));
        assert_eq!(p.to_url(), "http://u:p%40s@h.example:8080");
        let shop = parse_proxy("socks5://1.2.3.4:1080:login:pw").unwrap();
        assert_eq!(
            (shop.port, shop.auth.clone()),
            (1080, Some(("login".into(), "pw".into())))
        );
        assert_eq!(
            parse_proxy("1.2.3.4:8080:login:pw").unwrap().shown(),
            "socks5://1.2.3.4:8080"
        );
        assert!(parse_proxy("socks5h://[::1]:1080").is_ok());
        assert!(parse_proxy("ftp://h:1").is_err());
        assert!(parse_proxy("https://h:1").is_err());
        assert!(parse_proxy("host").is_err());
        assert!(!parse_proxy("socks5://u:secret@")
            .unwrap_err()
            .contains("secret"));
        let v = Net::Proxy {
            url: "socks5://u:secret@1.2.3.4:1080".into(),
        }
        .view();
        assert_eq!((v.label.as_str(), v.login), ("socks5://1.2.3.4:1080", true));
        assert!(!format!("{v:?}").contains("secret"));
    }

    async fn socks_hello(port: u16, host: &str, to: u16) -> (TcpStream, u8) {
        let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        c.write_all(&[5, 1, 0]).await.unwrap();
        let mut r = [0u8; 2];
        c.read_exact(&mut r).await.unwrap();
        let mut req = vec![5, 1, 0, 3, host.len() as u8];
        req.extend_from_slice(host.as_bytes());
        req.extend_from_slice(&to.to_be_bytes());
        c.write_all(&req).await.unwrap();
        let mut rep = [0u8; 10];
        c.read_exact(&mut rep).await.unwrap();
        (c, rep[1])
    }

    /// An echo server and a SOCKS5 proxy with a login in front of it.
    async fn echo_and_proxy() -> (u16, u16) {
        let echo = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let echo_port = echo.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut c, _) = echo.accept().await.unwrap();
                tokio::spawn(async move {
                    let (mut r, mut w) = c.split();
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                });
            }
        });
        let proxy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let proxy_port = proxy.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut c, _) = proxy.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut b = [0u8; 4];
                    c.read_exact(&mut b).await.unwrap(); // 5 2 0 2
                    c.write_all(&[5, 2]).await.unwrap();
                    let mut v = [0u8; 2];
                    c.read_exact(&mut v).await.unwrap();
                    let mut u = vec![0u8; v[1] as usize];
                    c.read_exact(&mut u).await.unwrap();
                    let n = c.read_u8().await.unwrap();
                    let mut p = vec![0u8; n as usize];
                    c.read_exact(&mut p).await.unwrap();
                    let good = u == b"user" && p == b"p@ss";
                    c.write_all(&[1, if good { 0 } else { 1 }]).await.unwrap();
                    if !good {
                        return;
                    }
                    let mut h = [0u8; 4];
                    c.read_exact(&mut h).await.unwrap();
                    let n = c.read_u8().await.unwrap();
                    let mut name = vec![0u8; n as usize];
                    c.read_exact(&mut name).await.unwrap();
                    let port = c.read_u16().await.unwrap();
                    let mut up = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                        .await
                        .unwrap();
                    c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
                });
            }
        });
        (echo_port, proxy_port)
    }

    async fn roundtrip(c: &mut TcpStream) {
        c.write_all(b"ping").await.unwrap();
        let mut got = [0u8; 4];
        c.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"ping");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn lanes_switch_between_direct_proxy_and_nothing() {
        let rt = tokio::runtime::Handle::current();
        let (echo, proxy) = echo_and_proxy().await;
        // the browser asks by name: "localhost" goes to the proxy as a name
        let port = set_lane(&rt, "t-proxy", Some(&Net::Direct)).unwrap();
        let (mut c, code) = socks_hello(port, "localhost", echo).await;
        assert_eq!(code, 0);
        roundtrip(&mut c).await;

        let net = Net::Proxy {
            url: format!("socks5://user:p%40ss@127.0.0.1:{proxy}"),
        };
        assert_eq!(
            set_lane(&rt, "t-proxy", Some(&net)).unwrap(),
            port,
            "same port"
        );
        let (mut c, code) = socks_hello(port, "localhost", echo).await;
        assert_eq!(code, 0);
        roundtrip(&mut c).await;

        let wrong = Net::Proxy {
            url: format!("socks5://user:nope@127.0.0.1:{proxy}"),
        };
        set_lane(&rt, "t-proxy", Some(&wrong)).unwrap();
        let (_, code) = socks_hello(port, "localhost", echo).await;
        assert_ne!(code, 0, "a proxy that refuses the login: no way around it");

        // a connection opened before a switch is closed by it: no old IP over a kept connection
        set_lane(&rt, "t-proxy", Some(&net)).unwrap();
        let (mut kept, code) = socks_hello(port, "localhost", echo).await;
        assert_eq!(code, 0);
        roundtrip(&mut kept).await;
        set_lane(&rt, "t-proxy", Some(&Net::Direct)).unwrap();
        let mut b = [0u8; 1];
        let n = tokio::time::timeout(Duration::from_secs(5), kept.read(&mut b))
            .await
            .expect("closed at once");
        assert!(matches!(n, Ok(0) | Err(_)), "old connection closed");

        set_lane(&rt, "t-proxy", None).unwrap();
        let (_, code) = socks_hello(port, "localhost", echo).await;
        assert_eq!(code, 1, "nothing behind the lane: refused");

        // the check names the login problem
        let err = proxy_open(
            &parse_proxy(&format!("socks5://user:nope@127.0.0.1:{proxy}")).unwrap(),
            "localhost",
            echo,
        )
        .await
        .unwrap_err();
        assert_eq!(err, ProxyFail::Auth);
    }

    /// WireGuard behind lanes: data both ways, two lanes share one tunnel, refused once it is gone.
    #[tokio::test(flavor = "multi_thread")]
    async fn browser_goes_through_the_tunnel() {
        use crate::wg::tests::{conf_for, fake_server, keypair};
        let (server_s, server_p) = keypair();
        let (client_s, client_p) = keypair();
        let endpoint = fake_server(server_s, client_p).await;
        let cfg = conf_for(client_s, server_p, endpoint);
        let conf = format!(
            "[Interface]\nPrivateKey={}\nAddress=10.8.0.2/32\nDNS=10.8.0.1\n[Peer]\nPublicKey={}\nEndpoint={endpoint}\n",
            { use base64::Engine as _; base64::engine::general_purpose::STANDARD.encode(client_s) },
            { use base64::Engine as _; base64::engine::general_purpose::STANDARD.encode(server_p) }
        );
        assert_eq!(wg::parse(&conf).unwrap(), cfg);
        let net = Net::Wg { conf };

        let rt = tokio::runtime::Handle::current();
        let p1 = set_lane(&rt, "t-wg1", Some(&net)).unwrap();
        let p2 = set_lane(&rt, "t-wg2", Some(&net)).unwrap();
        assert_eq!(
            lanes()
                .lock_ok()
                .ups
                .keys()
                .filter(|k| k.contains("\"wg\""))
                .count(),
            1
        );
        let mut tasks = Vec::new();
        for (n, port) in [(0u8, p1), (1u8, p2)] {
            tasks.push(tokio::spawn(async move {
                let (c, code) = socks_hello(port, "echo.test", 7).await;
                assert_eq!(code, 0, "SOCKS5 reply");
                // 300 KB: more than one socket buffer, so the flow control is exercised
                let data: Vec<u8> = (0..300_000u32).map(|i| (i as u8) ^ n).collect();
                let (mut rd, mut wr) = c.into_split();
                let send = data.clone();
                let w = tokio::spawn(async move {
                    wr.write_all(&send).await.unwrap();
                    wr
                });
                let mut got = vec![0u8; data.len()];
                rd.read_exact(&mut got).await.unwrap();
                let _wr = w.await.unwrap();
                assert!(got == data, "echo differs");
            }));
        }
        for t in tasks {
            tokio::time::timeout(Duration::from_secs(30), t)
                .await
                .unwrap()
                .unwrap();
        }
        assert_eq!(lane_status("t-wg1").unwrap().state, wg::State::Up);

        set_lane(&rt, "t-wg1", None).unwrap();
        set_lane(&rt, "t-wg2", None).unwrap();
        let (_, code) = socks_hello(p1, "echo.test", 7).await;
        assert_eq!(code, 1, "refused while the tunnel is off");
    }
}
