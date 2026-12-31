//! The only way out to the network. Every request passes the same gates: public addresses only,
//! robots.txt for pages, one shared rate queue per host, size and time caps, an honest name.
use crate::robots::Robots;
use crate::store::Store;
use std::fmt;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use ureq::config::Config as UreqConfig;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use url::Url;

pub const AGENT: &str = "colchis";
const PAGE_GAP_MS: i64 = 500;

/// Why a fetch did not return a page. The caller sees `explain` and `advice`.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    BadUrl(String),
    Private(String),
    Robots(String),
    Blocked(u16, String),
    Login(u16, String),
    Limited(String, i64),
    /// The site shuts this address out, so it is left alone for this many seconds.
    Shut(String, i64),
    Missing(u16, String),
    Server(u16, String),
    Timeout(String),
    Network(String, String),
    Unsupported(String),
    Local(String),
}

impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::BadUrl(_) => "bad_url",
            Refusal::Private(_) => "private_address",
            Refusal::Robots(_) => "robots_disallow",
            Refusal::Blocked(..) => "site_refused",
            Refusal::Login(..) => "login_required",
            Refusal::Limited(..) => "rate_limited",
            Refusal::Shut(..) => "address_blocked",
            Refusal::Missing(..) => "not_found",
            Refusal::Server(..) => "server_error",
            Refusal::Timeout(_) => "timeout",
            Refusal::Network(..) => "network_error",
            Refusal::Unsupported(_) => "unsupported",
            Refusal::Local(_) => "local_setup",
        }
    }
    /// True when the site itself said no, so trying again or trying harder is wrong.
    pub fn is_no(&self) -> bool {
        matches!(self, Refusal::Robots(_) | Refusal::Blocked(..) | Refusal::Login(..) | Refusal::Shut(..))
    }
}

pub(crate) fn span(secs: i64) -> String {
    match secs {
        ..120 => format!("{secs} s"),
        120..7200 => format!("{} minutes", (secs + 59) / 60),
        _ => format!("{} hours", (secs + 3599) / 3600),
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Refusal::BadUrl(u) => write!(f, "Not a usable web address: {u}"),
            Refusal::Private(h) => write!(f, "{h} is a private or local address, which Colchis never contacts."),
            Refusal::Robots(h) => write!(f, "{h} asks automated readers to stay out of this path in its robots.txt."),
            Refusal::Blocked(c, h) => write!(f, "{h} refused an automated reader (HTTP {c} or a bot check)."),
            Refusal::Login(c, h) => write!(f, "{h} wants a signed-in user (HTTP {c})."),
            Refusal::Limited(h, s) => write!(f, "{h} is busy or has reached its limit; try again in {}.", span(*s)),
            Refusal::Shut(h, s) => write!(f, "{h} is refusing this internet address. Colchis leaves it alone for {}; asking sooner can make a block longer.", span(*s)),
            Refusal::Missing(c, u) => write!(f, "Nothing at {u} (HTTP {c})."),
            Refusal::Server(c, h) => write!(f, "{h} failed with HTTP {c}."),
            Refusal::Timeout(h) => write!(f, "{h} did not answer in time."),
            Refusal::Network(h, e) => write!(f, "Could not reach {h}: {e}."),
            Refusal::Unsupported(w) => write!(f, "{w}"),
            Refusal::Local(w) => write!(f, "{w}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Req<'a> {
    pub url: &'a str,
    /// Pages obey robots.txt. Documented APIs are governed by their own terms and `gap_ms`.
    pub page: bool,
    pub body: Option<String>,
    pub headers: Vec<(String, String)>,
    pub gap_ms: i64,
    /// Seconds the service wants to be left alone once it has blocked an address, if it says so.
    pub rest: i64,
    /// The request draws on an allowance that others to the same service do not, so its end stops only these.
    pub metered: bool,
    pub max_bytes: u64,
    pub deadline: Instant,
    /// The longest to wait for one answer, whatever the deadline.
    pub patience: Duration,
}

impl<'a> Req<'a> {
    pub fn page(url: &'a str, deadline: Instant) -> Self {
        Req { url, page: true, body: None, headers: vec![], gap_ms: PAGE_GAP_MS, rest: 0, metered: false, max_bytes: 12_000_000, deadline, patience: Duration::from_secs(90) }
    }
    pub fn api(url: &'a str, gap_ms: i64, deadline: Instant) -> Self {
        Req { page: false, gap_ms, patience: Duration::from_secs(25), ..Self::page(url, deadline) }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Resp {
    pub status: u16,
    pub url: String,
    pub ctype: String,
    pub etag: Option<String>,
    pub modified: Option<String>,
    pub body: Vec<u8>,
    pub truncated: bool,
}

pub struct Net {
    agent: ureq::Agent,
    pub store: Arc<Store>,
    name: String,
    allow_local: bool,
    contact: bool,
    proxy: Option<ureq::Proxy>,
}

/// Resolves names, then drops every address that is not on the public internet. The connection
/// uses exactly the addresses checked here, so a DNS answer cannot change between check and use.
struct PublicOnly {
    inner: DefaultResolver,
    allow_local: bool,
    /// The proxy from HTTPS_PROXY, which is often on this machine or network.
    proxy: Option<ureq::Proxy>,
}
impl fmt::Debug for PublicOnly {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("PublicOnly")
    }
}
impl Resolver for PublicOnly {
    fn resolve(&self, uri: &Uri, c: &UreqConfig, t: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = self.inner.resolve(uri, c, t)?;
        let mut keep = self.empty();
        let to_proxy = self.proxy.as_ref().is_some_and(|p| uri.host() == Some(p.host()) && uri.port_u16().unwrap_or(p.port()) == p.port());
        for a in all.iter().filter(|a| self.allow_local || to_proxy || is_public(a.ip())) {
            keep.push(*a);
        }
        if keep.is_empty() {
            return Err(ureq::Error::Io(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "private address")));
        }
        Ok(keep)
    }
}

pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => public_v6(v6),
    }
}
fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || a == 0
        || a >= 224
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19)))
}
fn public_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    // Only global unicast, minus documentation, Teredo and other special blocks, and 6to4,
    // which can carry a private IPv4 address inside.
    (s[0] & 0xe000) == 0x2000 && !(s[0] == 0x2001 && (s[1] == 0xdb8 || s[1] < 0x200)) && s[0] != 0x2002 && s[0] != 0x3fff
}

/// Mozilla's certificates, or the ones in the file that SSL_CERT_FILE names.
fn roots() -> ureq::tls::RootCerts {
    let pem = std::env::var_os("SSL_CERT_FILE").and_then(|f| std::fs::read(f).ok()).unwrap_or_default();
    let certs: Vec<_> = ureq::tls::parse_pem(&pem)
        .filter_map(|i| match i {
            Ok(ureq::tls::PemItem::Certificate(c)) => Some(c),
            _ => None,
        })
        .collect();
    if certs.is_empty() { ureq::tls::RootCerts::WebPki } else { certs.into_iter().into() }
}

impl Net {
    pub fn new(store: Arc<Store>, contact: Option<&str>) -> Net {
        Self::build(store, contact, false)
    }
    /// For offline tests against a server on this machine. Not reachable from the CLI or MCP.
    #[doc(hidden)]
    pub fn local_for_tests(store: Arc<Store>) -> Net {
        Self::build(store, None, true)
    }
    fn build(store: Arc<Store>, contact: Option<&str>, allow_local: bool) -> Net {
        let about = contact.map(|c| c.chars().filter(|c| !c.is_control()).collect::<String>());
        // One name for every site, chosen to say what this is. It is never changed to suit a site.
        let name = format!("Colchis/{} ({})", env!("CARGO_PKG_VERSION"), about.as_deref().unwrap_or("automated research tool"));
        // Some networks only let programs out through a proxy, and some of those re-sign TLS with
        // a certificate of their own. Both are named by the usual variables.
        let proxy = if allow_local { None } else { ureq::Proxy::try_from_env() };
        let config = UreqConfig::builder()
            .proxy(proxy.clone())
            .tls_config(ureq::tls::TlsConfig::builder().root_certs(roots()).build())
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent(name.as_str())
            .max_response_header_size(64 * 1024)
            .max_idle_connections(16)
            .timeout_connect(Some(Duration::from_secs(6)))
            .build();
        let resolver = PublicOnly { inner: DefaultResolver::default(), allow_local, proxy: proxy.clone() };
        let agent = ureq::Agent::with_parts(config, DefaultConnector::new(), resolver);
        Net { agent, store, name, allow_local, contact: contact.is_some(), proxy }
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Host and port of the proxy in use, for `doctor`.
    pub fn proxy(&self) -> Option<String> {
        self.proxy.as_ref().map(|p| format!("{}:{}", p.host(), p.port()))
    }

    pub fn check(&self, raw: &str) -> Result<Url, Refusal> {
        let url = Url::parse(raw).map_err(|_| Refusal::BadUrl(raw.chars().take(200).collect()))?;
        let host = url.host_str().unwrap_or("").to_string();
        if raw.len() > 4000 || !matches!(url.scheme(), "http" | "https") || host.is_empty() || !url.username().is_empty() || url.password().is_some() {
            return Err(Refusal::BadUrl(raw.chars().take(200).collect()));
        }
        if self.allow_local {
            return Ok(url);
        }
        let literal = match url.host() {
            Some(url::Host::Ipv4(ip)) => Some(IpAddr::V4(ip)),
            Some(url::Host::Ipv6(ip)) => Some(IpAddr::V6(ip)),
            _ => None,
        };
        let name = host.trim_end_matches('.').to_ascii_lowercase();
        let local_name = !name.contains('.') || [".local", ".localhost", ".internal", ".lan", ".home.arpa", ".onion"].iter().any(|s| name.ends_with(s));
        if literal.map_or(local_name, |ip| !is_public(ip)) {
            return Err(Refusal::Private(host));
        }
        // A proxy does its own lookup, so a name that this machine knows to be private stops here.
        if let Some(p) = self.proxy.as_ref().filter(|_| literal.is_none())
            && !p.is_no_proxy(&url.as_str().parse().unwrap_or_default())
            && let Ok(found) = std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), 443))
            && !found.into_iter().any(|a| is_public(a.ip()))
        {
            return Err(Refusal::Private(host));
        }
        if !matches!(url.port_or_known_default(), Some(80 | 443 | 8080 | 8443)) {
            return Err(Refusal::Unsupported(format!("Port {} is not a web port Colchis will use.", url.port().unwrap_or(0))));
        }
        Ok(url)
    }

    pub fn robots(&self, url: &Url, deadline: Instant) -> Result<Robots, Refusal> {
        let origin = url.origin().ascii_serialization();
        let key = format!("robots:{origin}");
        if let Some((body, _)) = self.store.raw(&key) {
            return Ok(Robots::parse(&String::from_utf8_lossy(&body), AGENT));
        }
        let at = format!("{origin}/robots.txt");
        let mut req = Req::api(&at, 0, deadline);
        req.max_bytes = 512 * 1024;
        let (text, ttl) = match self.send(&req, 5, &mut |_| Ok(0)) {
            Ok(r) if r.ctype.contains("html") => (String::new(), 86400),
            Ok(r) => (String::from_utf8_lossy(&r.body).into_owned(), 86400),
            // RFC 9309: "unavailable" (4xx) means no rules; "unreachable" (5xx) means stay out.
            Err(Refusal::Missing(..) | Refusal::Blocked(..) | Refusal::Login(..)) => (String::new(), 86400),
            Err(Refusal::Server(..)) => ("User-agent: *\nDisallow: /".into(), 1800),
            Err(e) => return Err(e),
        };
        self.store.put_raw(&key, text.as_bytes(), ttl);
        Ok(Robots::parse(&text, AGENT))
    }

    pub fn fetch(&self, req: &Req) -> Result<Resp, Refusal> {
        self.send(req, 6, &mut |url: &Url| {
            if !req.page {
                return Ok(req.gap_ms);
            }
            let r = self.robots(url, req.deadline)?;
            let path = &url[url::Position::BeforePath..url::Position::AfterQuery];
            if !r.allowed(path) {
                return Err(Refusal::Robots(url.host_str().unwrap_or("").into()));
            }
            Ok(req.gap_ms.max((r.delay.unwrap_or(0.0).min(30.0) * 1000.0) as i64))
        })
    }

    /// Follow redirects by hand so every hop passes the same checks as the first.
    fn send(&self, req: &Req, hops: usize, gate: &mut dyn FnMut(&Url) -> Result<i64, Refusal>) -> Result<Resp, Refusal> {
        let mut url = self.check(req.url)?;
        let first_host = url.host_str().unwrap_or("").to_string();
        for _ in 0..hops {
            let host = url.host_str().unwrap_or("").to_string();
            let purse = if req.metered { format!("the search of {host}") } else { host.clone() };
            if let Some((who, (s, shut))) = [&host, &purse].into_iter().find_map(|h| self.store.held(h).map(|x| (h.clone(), x))) {
                return Err(if shut { Refusal::Shut(who, s) } else { Refusal::Limited(who, s) });
            }
            let mut gap = gate(&url)?;
            // Wikimedia allows a client without a contact address 10 requests a minute, across all
            // its sites, and 200 with one. Stay under that instead of running into it.
            let wiki = ["wikipedia.org", "wikidata.org", "wikimedia.org"].iter().any(|w| host.ends_with(w));
            let (queue, burst) = if wiki && gap > 0 { ("wikimedia", 4) } else { (host.as_str(), 1) };
            if wiki && gap > 0 {
                gap = gap.max(if self.contact { 350 } else { 10_000 });
            }
            // A data service gets one request at a time: the next starts after the answer to the last.
            let _place = if gap > 0 && !req.page { Some(self.place(&host, gap, req.deadline)?) } else { None };
            if gap > 0 {
                let wait = Duration::from_millis(self.store.slot(queue, gap, burst) as u64);
                if Instant::now() + wait >= req.deadline {
                    self.store.unslot(queue, gap);
                    return Err(Refusal::Limited(host, wait.as_secs() as i64 + 1));
                }
                std::thread::sleep(wait);
            }
            let left = req.deadline.saturating_duration_since(Instant::now()).min(req.patience);
            if left < Duration::from_millis(50) {
                return Err(Refusal::Timeout(host));
            }
            let mut b = ureq::http::Request::builder().uri(url.as_str()).header("accept-language", "en;q=0.9, *;q=0.5");
            if !req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("accept")) {
                b = b.header("accept", if req.page { "text/html, text/markdown;q=0.9, application/pdf;q=0.8, */*;q=0.5" } else { "*/*" });
            }
            // Caller headers can carry a key, so they never follow a redirect to another host. The
            // format asked for is no secret, and the DOI resolver passes it on.
            for (k, v) in req.headers.iter().filter(|(k, _)| host == first_host || k.eq_ignore_ascii_case("accept")) {
                b = b.header(k, v);
            }
            let sent = match &req.body {
                Some(body) => {
                    let r = b.method("POST").body(body.as_str()).map_err(|e| Refusal::BadUrl(e.to_string()))?;
                    self.agent.run(self.agent.configure_request(r).timeout_global(Some(left)).build())
                }
                None => {
                    let r = b.method("GET").body(()).map_err(|e| Refusal::BadUrl(e.to_string()))?;
                    self.agent.run(self.agent.configure_request(r).timeout_global(Some(left)).build())
                }
            };
            let mut resp = sent.map_err(|e| {
                let e = net_error(&host, e);
                // A data service that twice in a row takes too long is left alone for a while.
                if matches!(e, Refusal::Timeout(_)) && !req.page {
                    self.store.refused(&host, 0, 0, false);
                }
                e
            })?;
            let status = resp.status().as_u16();
            let head = |k: &str| resp.headers().get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                let to = head("location").ok_or(Refusal::Server(status, host))?;
                let next = url.join(&to).map_err(|_| Refusal::BadUrl(short(&to)))?;
                url = self.check(next.as_str())?;
                continue;
            }
            let retry = head("retry-after").and_then(|v| v.trim().parse::<i64>().ok());
            let mut out = Resp {
                status,
                url: url.to_string(),
                ctype: head("content-type").unwrap_or_default().chars().take(120).collect::<String>().to_ascii_lowercase(),
                etag: head("etag"),
                modified: head("last-modified"),
                ..Default::default()
            };
            let mitigated = head("cf-mitigated").is_some();
            let spent = (status == 403 && head("x-ratelimit-remaining").as_deref() == Some("0"))
                .then(|| head("x-ratelimit-reset").and_then(|v| v.parse::<i64>().ok()).map_or(60, |t| t - crate::store::now()).clamp(1, 3600));
            let mut reader = resp.body_mut().with_config().limit(u64::MAX).reader().take(req.max_bytes + 1);
            if let Err(e) = reader.read_to_end(&mut out.body)
                && out.body.is_empty()
                && status == 200
            {
                return Err(Refusal::Network(host, short(&e.to_string())));
            }
            if out.body.len() as u64 > req.max_bytes {
                out.body.truncate(req.max_bytes as usize);
                out.truncated = true;
            }
            // Some APIs say "too many requests" with 403 and a counter at zero.
            if let Some(reset) = spent {
                return Err(Refusal::Limited(host.clone(), self.store.refused(&host, 30, reset, false)));
            }
            if mitigated || bot_check(&out) {
                self.store.refused(&host, 0, 0, true);
                return Err(Refusal::Blocked(status, host));
            }
            if status < 500 && !matches!(status, 401 | 403 | 406 | 407 | 429 | 451) {
                self.store.answered(&host);
                self.store.answered(&purse);
            }
            return match status {
                200..=299 | 304 => Ok(out),
                401 | 407 => Err(Refusal::Login(status, host)),
                429 => {
                    let s = self.store.refused(&purse, 30, retry.unwrap_or(0).clamp(0, 86400), false);
                    Err(Refusal::Limited(purse, s))
                }
                403 if req.rest > 0 => Err(Refusal::Shut(host.clone(), self.store.refused(&host, 0, req.rest, true))),
                403 => {
                    self.store.refused(&host, 0, 0, true);
                    Err(Refusal::Blocked(status, host))
                }
                406 | 451 => Err(Refusal::Blocked(status, host)),
                400..=499 if status != 404 && api_error(&out).is_some() => Err(Refusal::Unsupported(format!("{host} answered: \"{}\"", api_error(&out).unwrap_or_default()))),
                400..=499 => Err(Refusal::Missing(status, url.to_string())),
                _ => {
                    // "Service unavailable" is how many say "slow down".
                    if status == 503 || retry.is_some() {
                        self.store.refused(&host, 10, retry.unwrap_or(0).clamp(0, 86400), false);
                    }
                    Err(Refusal::Server(status, host))
                }
            };
        }
        Err(Refusal::Network(url.host_str().unwrap_or("").into(), "too many redirects".into()))
    }
}

/// The one place at a data service, given back when the answer is in.
struct Place<'a>(&'a Store, String);
impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.leave(&self.1);
    }
}
impl Net {
    fn place(&self, host: &str, gap: i64, deadline: Instant) -> Result<Place<'_>, Refusal> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now()).as_millis() as i64;
            if left < 50 {
                return Err(Refusal::Limited(host.into(), gap / 1000 + 1));
            }
            // A Colchis that was killed gives its place back after a minute.
            if self.store.enter(host, left.min(60_000) + 1000) {
                return Ok(Place(&self.store, host.into()));
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }
}

/// The reason an API gives in its own words. Some report a spent quota as a plain bad request.
fn api_error(r: &Resp) -> Option<String> {
    let v: serde_json::Value = r.ctype.contains("json").then(|| serde_json::from_slice(&r.body).ok())??;
    let e = ["error_message", "message", "error"].iter().find_map(|k| v.get(k)?.as_str().or(v[k]["message"].as_str()))?;
    Some(short(e)).filter(|e| !e.is_empty())
}

/// A page that tests for a human instead of answering. Colchis stops there.
fn bot_check(r: &Resp) -> bool {
    if !r.ctype.contains("html") || r.body.len() > 200_000 {
        return false;
    }
    let head = String::from_utf8_lossy(&r.body[..r.body.len().min(20_000)]);
    let title = head.split("<title").nth(1).and_then(|t| t.split("</title").next()).unwrap_or("");
    [
        "Just a moment",
        "Attention Required",
        "not a bot",
        "Are you a robot",
        "Access Denied",
        "Verify you are human",
        "Human Verification",
        "Bot Verification",
        "Pardon Our Interruption",
        "Client Challenge",
        "Checking your browser",
    ]
    .iter()
    .any(|m| title.contains(m))
        // Cloudflare also adds a script of this name, under scripts/jsd, to pages it has served normally.
        || head.match_indices("/cdn-cgi/challenge-platform/").any(|(i, m)| !head[i + m.len()..].chars().take(24).collect::<String>().contains("scripts/jsd") && (r.status != 200 || r.body.len() < 15_000))
        || ["captcha-delivery.com", "px-captcha", "_Incapsula_Resource", "awsWafCookieDomainList"]
            .iter()
            .any(|m| head.contains(m) && (r.status != 200 || r.body.len() < 15_000))
}

fn net_error(host: &str, e: ureq::Error) -> Refusal {
    match e {
        ureq::Error::Timeout(_) => Refusal::Timeout(host.into()),
        ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Refusal::Private(host.into()),
        ureq::Error::HostNotFound => Refusal::Network(host.into(), "no such host".into()),
        e => Refusal::Network(host.into(), short(&e.to_string())),
    }
}
fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(120).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_api_says_why_in_its_own_words() {
        let f = |body: &str| api_error(&Resp { status: 400, url: String::new(), ctype: "application/json".into(), etag: None, modified: None, body: body.into(), truncated: false });
        assert_eq!(f(r#"{"error_id":502,"error_message":"too many requests from this IP"}"#).as_deref(), Some("too many requests from this IP"));
        assert_eq!(f(r#"{"error":{"message":"bad field"}}"#).as_deref(), Some("bad field"));
        assert_eq!(f("[]"), None);
    }
    #[test]
    fn a_served_page_is_not_a_bot_check() {
        let f = |body: &str| bot_check(&Resp { status: 200, url: String::new(), ctype: "text/html".into(), etag: None, modified: None, body: body.into(), truncated: false });
        assert!(!f("<title>Value</title><p>1.674</p><script>u='/cdn-cgi/challenge-platform/scripts/jsd/main.js'</script>"));
        assert!(!f("<title>Value</title><script>u='/cdn-cgi/challenge-platform/h/b/scripts/jsd/x/main.js'</script>"));
        assert!(f("<title>x</title><script src='/cdn-cgi/challenge-platform/h/b/orchestrate/chl_page/v1'></script>"));
    }
    #[test]
    fn only_public_addresses() {
        for bad in [
            "127.0.0.1",
            "10.1.1.1",
            "192.168.0.1",
            "172.16.5.5",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "198.18.0.1",
            "::1",
            "::",
            "fe80::1",
            "fc00::1",
            "fd00:ec2::254",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
            "2002:7f00:1::",
            "2001:db8::1",
            "2001::1",
        ] {
            assert!(!is_public(bad.parse().unwrap()), "{bad}");
        }
        for good in ["1.1.1.1", "140.82.112.3", "2606:4700::1111", "2a00:1450:4001::1", "2001:4860:4860::8888"] {
            assert!(is_public(good.parse().unwrap()), "{good}");
        }
    }
    #[test]
    fn url_gate() {
        let n = Net::new(Arc::new(Store::memory()), None);
        for bad in [
            "http://localhost/",
            "http://127.1/",
            "http://2130706433/",
            "http://0x7f.1/",
            "http://[::1]/",
            "http://router.lan/",
            "http://intranet/",
            "file:///etc/passwd",
            "ftp://a.com/",
            "http://user:pw@example.com/",
            "http://example.com:22/",
            "http://metadata.google.internal/",
        ] {
            assert!(n.check(bad).is_err(), "{bad}");
        }
        assert!(n.check("https://example.com/a?b").is_ok());
    }
    #[test]
    fn recognises_bot_checks() {
        let r = |status, body: &str| Resp { status, ctype: "text/html".into(), body: body.into(), ..Default::default() };
        assert!(bot_check(&r(403, "<title>Just a moment...</title>")));
        assert!(bot_check(&r(200, "<title>Making sure you&#39;re not a bot!</title>")));
        assert!(!bot_check(&r(200, "<title>How to write a bot</title>hello")));
    }
}
