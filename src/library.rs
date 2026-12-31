//! The library: data providers described in TOML, one file each. The engine here fills in URL
//! templates, walks the answer and returns records that all have the same shape.
use crate::net::{Net, Refusal, Req};
use crate::store::now;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

include!(concat!(env!("OUT_DIR"), "/connectors.rs"));

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provider {
    #[serde(skip)]
    pub id: String,
    pub title: String,
    pub about: String,
    pub home: String,
    /// Licence of the data, in a few words.
    pub licence: String,
    /// Page with the API terms or documentation, read when this file was written.
    pub terms: String,
    /// Shortest time between two requests to one of its hosts.
    #[serde(default = "gap")]
    pub rate_ms: i64,
    /// Hours the service asks to be left alone after it has blocked an address.
    #[serde(default)]
    pub rest_h: i64,
    /// The data may only be used non-commercially.
    #[serde(default)]
    pub noncommercial: bool,
    /// The provider publishes these facts itself, rather than collecting them from others.
    #[serde(default)]
    pub primary: bool,
    pub key: Option<Key>,
    #[serde(default)]
    pub op: Vec<Op>,
    #[serde(default)]
    pub read: Vec<ReadRule>,
}
fn gap() -> i64 {
    1000
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub env: String,
    pub query: Option<String>,
    pub header: Option<String>,
    #[serde(default)]
    pub prefix: String,
    /// Without the key the provider does not work at all.
    #[serde(default)]
    pub need: bool,
    pub get: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Op {
    pub id: String,
    pub about: String,
    pub params: BTreeMap<String, Param>,
    pub url: String,
    pub body: Option<String>,
    pub headers: BTreeMap<String, String>,
    /// json (default), xml, csv or text.
    pub format: String,
    pub steps: Vec<Step>,
    /// Path to the list of records. "<name>" is replaced by a parameter.
    pub items: String,
    /// The list is oldest first, so read it from the end.
    pub newest_last: bool,
    /// Path to a number that orders the list, lowest first.
    pub sort: String,
    pub title: String,
    pub link: String,
    pub text: String,
    pub date: String,
    pub fields: Map<String, Value>,
    pub ttl_h: Option<f64>,
    /// Question classes this operation serves in a general search.
    pub classes: Vec<String>,
    /// Patterns that call it directly. Capture groups become {1}, {2}, or named parameters.
    pub triggers: Vec<String>,
    /// How a question becomes the main parameter: terms (default), raw or entity.
    pub ask: String,
    pub weight: Option<f32>,
    /// Records are answers in themselves, so search does not need to open their link.
    pub direct: bool,
    /// A search that is counted, by a service that answers its other operations freely.
    pub metered: bool,
    /// Gives a whole chapter at once; search picks the fitting records itself.
    /// The text is the whole document, so there is nothing more to open.
    #[serde(default)]
    pub complete: bool,
    #[serde(default)]
    pub long: bool,
    /// Where the whole document can be read, when that is not the record's link.
    pub full: String,
    /// A known call and a pattern its answer must contain. Used by the live check.
    pub sample: BTreeMap<String, String>,
    pub expect: String,
}

impl Op {
    /// The parameter an operation is about: the only required one, or else the only one.
    pub fn main_param(&self) -> Option<&str> {
        let need: Vec<&String> = self.params.iter().filter(|(_, p)| p.default.is_none()).map(|(k, _)| k).collect();
        match (need.as_slice(), self.params.len()) {
            ([one], _) => Some(one),
            ([], 1) => self.params.keys().next().map(String::as_str),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Param {
    pub about: String,
    pub default: Option<String>,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub url: String,
    pub set: BTreeMap<String, String>,
}
/// A web address that has an official machine-readable twin.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadRule {
    pub r#match: String,
    pub op: String,
    pub set: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Record {
    pub title: String,
    pub url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub full: String,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub fields: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Answer {
    pub provider: String,
    pub op: String,
    pub records: Vec<Record>,
    /// The exact request, without any key, so the caller can check it.
    pub request: String,
    pub licence: String,
    pub fetched: i64,
}

pub struct Library {
    pub providers: Vec<Provider>,
    /// Files that could not be used, with the reason.
    pub problems: Vec<String>,
    pub commercial: bool,
    triggers: Vec<(usize, usize, Regex)>,
    reads: Vec<(usize, usize, Regex)>,
}

impl Library {
    pub fn load(extra: Option<&Path>, commercial: bool) -> Library {
        let mut lib = Library { providers: vec![], problems: vec![], commercial, triggers: vec![], reads: vec![] };
        for (id, text) in FILES {
            if *id != "atlas" {
                lib.add(id, text);
            }
        }
        let mut files: Vec<_> = extra.and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path()).collect();
        files.sort();
        for p in files.iter().filter(|p| p.extension().is_some_and(|x| x == "toml")) {
            let id = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
            match std::fs::read_to_string(p) {
                Ok(t) => lib.add(&id, &t),
                Err(e) => lib.problems.push(format!("{id}: {e}")),
            }
        }
        for (i, p) in lib.providers.iter().enumerate() {
            for (j, o) in p.op.iter().enumerate() {
                for t in &o.triggers {
                    match Regex::new(t) {
                        Ok(r) => lib.triggers.push((i, j, r)),
                        Err(e) => lib.problems.push(format!("{}.{}: {e}", p.id, o.id)),
                    }
                }
            }
            for (j, r) in p.read.iter().enumerate() {
                match Regex::new(&r.r#match) {
                    Ok(x) => lib.reads.push((i, j, x)),
                    Err(e) => lib.problems.push(format!("{} read rule: {e}", p.id)),
                }
            }
        }
        lib
    }
    fn add(&mut self, id: &str, text: &str) {
        match toml::from_str::<Provider>(text) {
            Ok(mut p) => {
                p.id = id.to_string();
                for r in &p.read {
                    if !p.op.iter().any(|o| o.id == r.op) {
                        self.problems.push(format!("{id}: read rule names unknown operation {}", r.op));
                    }
                }
                self.providers.retain(|q| q.id != id); // a user's file replaces the built-in one
                self.providers.push(p);
            }
            Err(e) => self.problems.push(format!("{id}: {}", e.message())),
        }
    }
    pub fn provider(&self, id: &str) -> Option<&Provider> {
        self.providers.iter().find(|p| p.id == id)
    }
    /// Look up "provider.operation".
    pub fn op(&self, name: &str) -> Option<(&Provider, &Op)> {
        let (p, o) = name.split_once('.')?;
        let p = self.provider(p)?;
        Some((p, p.op.iter().find(|x| x.id == o)?))
    }
    /// Can this provider be used as things stand?
    pub fn ready(&self, p: &Provider) -> bool {
        !(self.commercial && p.noncommercial) && p.key.as_ref().is_none_or(|k| !k.need || key_value(k).is_some())
    }
    /// Operations whose trigger matches the question, with the captured parameters.
    pub fn triggered(&self, question: &str) -> Vec<(&Provider, &Op, BTreeMap<String, String>)> {
        let mut out: Vec<(&Provider, &Op, BTreeMap<String, String>)> = vec![];
        for (i, j, r) in &self.triggers {
            let (p, o) = (&self.providers[*i], &self.providers[*i].op[*j]);
            if !self.ready(p) || out.iter().any(|(q, x, _)| q.id == p.id && x.id == o.id) {
                continue;
            }
            if let Some(c) = r.captures(question) {
                out.push((p, o, captures(r, &c)));
            }
        }
        out
    }
    pub fn twin(&self, url: &str) -> Option<(&Provider, &Op, BTreeMap<String, String>)> {
        self.reads.iter().find_map(|(i, j, r)| {
            let (p, c) = (&self.providers[*i], r.captures(url)?);
            let rule = &p.read[*j];
            let caps = captures(r, &c);
            let vars = rule.set.iter().map(|(k, t)| (k.clone(), fill(t, &Value::Null, &caps, false))).collect();
            self.ready(p).then_some((p, p.op.iter().find(|o| o.id == rule.op)?, vars))
        })
    }

    pub fn call(&self, net: &Net, p: &Provider, o: &Op, given: &BTreeMap<String, String>, limit: usize, deadline: Instant) -> Result<Answer, Refusal> {
        if self.commercial && p.noncommercial {
            return Err(Refusal::Local(format!("{} allows non-commercial use only, and this setup is marked commercial.", p.title)));
        }
        let key = p.key.as_ref().and_then(key_value);
        if let Some(k) = p.key.as_ref().filter(|k| k.need && key.is_none()) {
            return Err(Refusal::Local(format!("{} needs a free key. Get one at {} and set {}.", p.title, k.get, k.env)));
        }
        let mut vars = given.clone();
        vars.retain(|_, v| !v.trim().is_empty());
        for (name, d) in &o.params {
            if !vars.contains_key(name) {
                match &d.default {
                    Some(v) => vars.insert(name.clone(), fill(v, &Value::Null, &BTreeMap::new(), false)),
                    None => return Err(Refusal::Local(format!("{}.{} needs '{name}': {}", p.id, o.id, d.about))),
                };
            }
        }
        vars.insert("limit".into(), limit.clamp(1, 100).to_string());
        for s in &o.steps {
            let url = fill(&s.url, &Value::Null, &vars, true);
            let (body, _) = self.request(net, p, o, &url, None, key.as_deref(), deadline)?;
            let v = parse(&body, "json").map_err(Refusal::Unsupported)?;
            for (name, path) in &s.set {
                let got = fill(&insert(path, &vars), &v, &vars, false);
                if got.is_empty() {
                    return Err(Refusal::Missing(404, format!("{} (no match for that name)", p.title)));
                }
                vars.insert(name.clone(), got);
            }
        }
        let url = fill(&o.url, &Value::Null, &vars, true);
        let body = o.body.as_ref().map(|b| fill_json(b, &vars));
        let (bytes, fetched) = self.request(net, p, o, &url, body, key.as_deref(), deadline)?;
        let cached = |secs| net.store.put_raw(&format!("api:{url} {}", o.body.as_ref().map(|b| fill_json(b, &vars)).unwrap_or_default()), &bytes, secs);
        let data = parse(&bytes, &o.format).map_err(|e| {
            cached(60);
            Refusal::Unsupported(format!("{}: {e}", p.title))
        })?;
        let mut records = vec![];
        let picked = path(&data, &insert(&o.items, &vars));
        let mut items: Vec<&Value> = match picked.as_slice() {
            [Value::Array(a)] => a.iter().collect(),
            [Value::Null] => vec![],
            other => other.to_vec(),
        };
        if !o.sort.is_empty() {
            items.sort_by_key(|i| path(i, &o.sort).first().and_then(|v| v.as_i64()).unwrap_or(i64::MAX));
        }
        if o.newest_last {
            items.reverse();
        }
        for item in items.into_iter().take(limit) {
            let get = |t: &str| fill(t, item, &vars, false);
            let mut fields = Map::new();
            for (k, t) in &o.fields {
                let Some(t) = t.as_str() else { continue };
                // A bare path keeps the JSON type; a template gives text.
                let v = if t.contains('{') {
                    Value::from(get(t))
                } else {
                    match path(item, t).as_slice() {
                        [] => Value::Null,
                        [v] => (*v).clone(),
                        many => many.iter().map(|v| (*v).clone()).collect(),
                    }
                };
                if !v.is_null() && v != "" {
                    fields.insert(k.clone(), v);
                }
            }
            let r = Record { title: get(&o.title), url: get(&o.link), text: get(&o.text), full: get(&o.full), date: crate::html::iso_date(&get(&o.date)), fields };
            if !(r.title.is_empty() && (r.text.is_empty() || !o.title.is_empty()) && r.fields.is_empty()) && !(r.url.is_empty() && o.link.contains("|need")) {
                records.push(r);
            }
        }
        if records.is_empty() {
            // An empty answer may be a passing fault, so it is not worth keeping for long.
            cached(300);
            if let Some(e) = ["error", "message", "messages"].iter().find_map(|k| data.get(k)).filter(|e| !e.is_null() && !scalar(e).is_empty()) {
                return Err(Refusal::Unsupported(format!("{} answered: \"{}\"", p.title, scalar(e).chars().filter(|c| !c.is_control()).take(160).collect::<String>())));
            }
        }
        Ok(Answer { provider: p.id.clone(), op: o.id.clone(), records, request: url, licence: p.licence.clone(), fetched })
    }

    #[allow(clippy::too_many_arguments)]
    fn request(&self, net: &Net, p: &Provider, o: &Op, url: &str, body: Option<String>, key: Option<&str>, deadline: Instant) -> Result<(Vec<u8>, i64), Refusal> {
        let cache = format!("api:{url} {}", body.as_deref().unwrap_or(""));
        if let Some(hit) = net.store.raw(&cache) {
            return Ok(hit);
        }
        let mut full = url.to_string();
        let mut headers: Vec<(String, String)> = o.headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        if body.is_some() && !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
            headers.push(("content-type".into(), "application/json".into()));
        }
        if let (Some(k), Some(v)) = (&p.key, key) {
            if let Some(q) = &k.query {
                full += &format!("{}{q}={}", if full.contains('?') { '&' } else { '?' }, encode(v));
            }
            if let Some(h) = &k.header {
                headers.push((h.clone(), format!("{}{v}", k.prefix)));
            }
        }
        let req = Req { body, headers, max_bytes: 20_000_000, rest: p.rest_h * 3600, metered: o.metered, ..Req::api(&full, p.rate_ms, deadline) };
        let mut r = net.fetch(&req);
        // Some services answer "busy, try again" as a normal page. One polite second try, no more.
        if r.as_ref().is_ok_and(|r| r.body.len() < 2000 && String::from_utf8_lossy(&r.body).contains("too-busy")) {
            std::thread::sleep(std::time::Duration::from_secs(5));
            r = net.fetch(&req);
        }
        let r = r.map_err(|e| match e {
            // The address may hold a key, so the message names the clean one.
            Refusal::Missing(c, _) => Refusal::Missing(c, url.to_string()),
            e => e,
        })?;
        if r.truncated {
            return Err(Refusal::Unsupported(format!("{} sent more than 20 MB; narrow the request.", p.title)));
        }
        net.store.put_raw(&cache, &r.body, (o.ttl_h.unwrap_or(24.0) * 3600.0) as i64);
        Ok((r.body, now()))
    }
}

fn key_value(k: &Key) -> Option<String> {
    std::env::var(&k.env).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty() && !v.contains(['\n', '\r']))
}

fn captures(r: &Regex, c: &regex::Captures) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for (i, n) in r.capture_names().enumerate().skip(1) {
        if let Some(v) = c.get(i) {
            m.insert(n.map_or(i.to_string(), str::to_string), v.as_str().to_string());
        }
    }
    m
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Walk a dotted path: "a.0.b", "a.*.b" for every element, "a[k=v].b" for the elements where k is v.
pub fn path<'a>(v: &'a Value, p: &str) -> Vec<&'a Value> {
    let mut at = vec![v];
    for part in p.split('.').filter(|p| !p.is_empty()) {
        let (name, test) = part.split_once('[').map_or((part, None), |(n, t)| (n, t.trim_end_matches(']').split_once('=')));
        let mut next: Vec<&Value> = vec![];
        for v in at {
            if name == "*" {
                match v {
                    Value::Array(a) => next.extend(a),
                    Value::Object(o) => next.extend(o.values()),
                    Value::Null => {}
                    one => next.push(one), // a list of one, as XML and some APIs write it
                }
                continue;
            }
            let got = match (v, name.parse::<usize>()) {
                _ if name.is_empty() => Some(v),
                (Value::Array(a), Ok(i)) => a.get(i),
                (Value::Object(o), _) => o.get(name),
                _ => None,
            };
            match (got, test) {
                (Some(Value::Array(a)), Some((k, want))) => next.extend(a.iter().filter(|x| x.get(k).is_some_and(|y| scalar(y).eq_ignore_ascii_case(want)))),
                (Some(x), None) => next.push(x),
                _ => {}
            }
        }
        at = next;
    }
    at
}

fn scalar(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(scalar).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
        Value::Object(o) => o.get("#").or(o.get("info")).map(scalar).unwrap_or_else(|| v.to_string()),
        v => v.to_string(),
    }
}

/// Fill "{path|filter}" from an item, falling back to parameters. In a URL, values are encoded.
pub fn fill(t: &str, item: &Value, vars: &BTreeMap<String, String>, in_url: bool) -> String {
    let mut out = String::new();
    let mut rest = t;
    let (mut asked, mut found) = (0, 0);
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let Some(end) = rest[i..].find('}') else {
            break;
        };
        let mut parts = rest[i + 1..i + end].split('|');
        let name = parts.next().unwrap_or("");
        let mut v = if let Some(v) = vars.get(name) {
            v.clone()
        } else if let Some(h) = name.strip_prefix("hours") {
            let t = now() + h.parse::<i64>().unwrap_or(0) * 3600;
            format!("{}T{:02}:{:02}:00", day(t.div_euclid(86_400)), t.rem_euclid(86_400) / 3600, t.rem_euclid(3600) / 60)
        } else if let Some(d) = name.strip_prefix("today") {
            day(now() / 86400 + d.parse::<i64>().unwrap_or(0))
        } else {
            let all: Vec<String> = path(item, name).into_iter().map(scalar).filter(|s| !s.is_empty()).collect();
            let glue = if all.iter().any(|s| s.len() > 80) { "\n\n" } else { ", " };
            all.join(glue)
        };
        let mut encode_it = in_url;
        for f in parts {
            let (f, arg) = f.split_once(':').unwrap_or((f, ""));
            v = match f {
                "html" => strip_html(&v),
                "raw" => {
                    encode_it = false;
                    v
                }
                "lower" => v.to_lowercase(),
                "upper" => v.to_uppercase(),
                "pad" => format!("{v:0>width$}", width = arg.parse().unwrap_or(0)),
                "max" => v.chars().take(arg.parse().unwrap_or(500)).collect(),
                "last" => v.rsplit(if arg.is_empty() { "/" } else { arg }).next().unwrap_or("").to_string(),
                "first" => v.split(", ").next().unwrap_or("").to_string(),
                "cut" => v.replace(arg, ""),
                "digits" => v.chars().filter(char::is_ascii_digit).collect(),
                // Require every word: "a b" with prefix "all:" becomes "all:a AND all:b".
                "all" => v.split_whitespace().map(|w| format!("{arg}{w}")).collect::<Vec<_>>().join(" AND "),
                "commas" => {
                    let (sign, digits) = v.strip_prefix('-').map_or(("", v.as_str()), |d| ("-", d));
                    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
                    let mut s = String::from(sign);
                    for (i, c) in whole.chars().enumerate() {
                        if i > 0 && (whole.len() - i) % 3 == 0 {
                            s.push(',');
                        }
                        s.push(c);
                    }
                    if part.is_empty() { s } else { format!("{s}.{part}") }
                }
                "slug" => v.to_lowercase().split_whitespace().collect::<Vec<_>>().join("-"),
                "underscore" => v.replace(' ', "_"),
                "unix" => v.parse::<i64>().map(|s| day(if s > 100_000_000_000 { s / 86_400_000 } else { s / 86400 })).unwrap_or_default(),
                "wikitext" => crate::wikitext::plain(&v),
                "need" if v.is_empty() => return String::new(),
                "or" if v.is_empty() => arg.to_string(),
                // A path or a whole address, against the site it came from.
                "on" => url::Url::parse(arg).and_then(|b| b.join(&v)).map(String::from).unwrap_or_default(),
                "pre" if !v.is_empty() => format!("{arg}{v}"),
                _ => v,
            };
        }
        asked += 1;
        found += usize::from(!v.is_empty());
        out.push_str(&if encode_it { encode(&v) } else { v });
        rest = &rest[i + end + 1..];
    }
    out.push_str(rest);
    // A template whose every blank stayed empty says nothing.
    if asked > 0 && found == 0 && !in_url { String::new() } else { out }
}

/// Replace "<name>" with a parameter, where braces already mean something else.
fn insert(t: &str, vars: &BTreeMap<String, String>) -> String {
    vars.iter().fold(t.to_string(), |t, (k, v)| t.replace(&format!("<{k}>"), v))
}

/// Fill a JSON request body: values are escaped as JSON strings.
fn fill_json(t: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = t.to_string();
    for (k, v) in vars {
        let s = Value::from(v.as_str()).to_string();
        out = out.replace(&format!("<{k}>"), &s[1..s.len() - 1]);
    }
    out
}

pub fn strip_html(s: &str) -> String {
    if !s.contains(['<', '&']) {
        return s.to_string();
    }
    static BASE: OnceLock<url::Url> = OnceLock::new();
    let base = BASE.get_or_init(|| url::Url::parse("https://x.invalid/").unwrap());
    crate::text::plain(&crate::html::extract(&format!("<body>{s}</body>"), base, true).page.text)
}

/// Days since 1970 as yyyy-mm-dd (Howard Hinnant's civil_from_days).
pub fn day(z: i64) -> String {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

pub fn parse(bytes: &[u8], format: &str) -> Result<Value, String> {
    let text = || String::from_utf8_lossy(bytes);
    match format {
        "" | "json" => serde_json::from_slice(bytes).map_err(|_| "the answer was not JSON".into()),
        "xml" => {
            let t = text();
            let doc = roxmltree::Document::parse_with_options(&t, roxmltree::ParsingOptions { allow_dtd: true, nodes_limit: 2_000_000, ..Default::default() }).map_err(|e| format!("bad XML: {e}"))?;
            Ok(Value::Object(Map::from_iter([(doc.root_element().tag_name().name().to_string(), xml(doc.root_element(), 0))])))
        }
        "csv" => Ok(csv(&text())),
        "text" => Ok(Value::from(text())),
        f => Err(format!("unknown format {f}")),
    }
}

fn xml(n: roxmltree::Node, depth: usize) -> Value {
    let mut m = Map::new();
    for a in n.attributes() {
        m.insert(format!("@{}", a.name()), a.value().into());
    }
    let mixed = n.children().any(|c| c.is_element());
    let all = || n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect::<Vec<_>>().join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
    if mixed && depth < 60 {
        for c in n.children().filter(|c| c.is_element()) {
            let (k, v) = (c.tag_name().name().to_string(), xml(c, depth + 1));
            match m.get_mut(&k) {
                Some(Value::Array(a)) => a.push(v),
                Some(old) => *old = Value::Array(vec![old.take(), v]),
                None => {
                    m.insert(k, v);
                }
            }
        }
        if n.children().any(|c| c.is_text() && c.text().is_some_and(|t| !t.trim().is_empty())) {
            m.insert("#".into(), all().into());
        }
    } else if m.is_empty() {
        return all().into();
    } else {
        m.insert("#".into(), all().into());
    }
    m.into()
}

fn csv(t: &str) -> Value {
    let mut rows: Vec<Vec<String>> = vec![vec![String::new()]];
    let mut quoted = false;
    let mut it = t.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = it.next() {
        let cell = rows.last_mut().unwrap().last_mut().unwrap();
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                it.next();
                cell.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => rows.last_mut().unwrap().push(String::new()),
            '\n' if !quoted => rows.push(vec![String::new()]),
            '\r' if !quoted => {}
            c => cell.push(c),
        }
    }
    let mut rows = rows.into_iter().filter(|r| r.len() > 1 || !r[0].is_empty());
    let head = rows.next().unwrap_or_default();
    rows.map(|r| Value::Object(head.iter().cloned().zip(r.into_iter().map(Value::from)).collect())).collect()
}

/// A record as markdown, for reading.
pub fn render(r: &Record) -> String {
    let mut s = String::new();
    if !r.text.is_empty() {
        s += &r.text;
        s += "\n";
    }
    for (k, v) in &r.fields {
        let v = match v {
            Value::Array(a) if a.iter().any(|x| x.is_object()) => a.iter().take(60).map(|x| format!("\n- {}", x)).collect::<String>(),
            v => scalar(v),
        };
        s += &format!("- {k}: {v}\n");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn vars(p: &[(&str, &str)]) -> BTreeMap<String, String> {
        p.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }
    #[test]
    fn paths() {
        let v = json!({"a":[{"k":"x","n":1},{"k":"y","n":2}],"b":{"c":"d"}});
        assert_eq!(path(&v, "a.*.n").len(), 2);
        assert_eq!(path(&v, "a[k=y].n"), [&json!(2)]);
        assert_eq!(path(&v, "a.0.k"), [&json!("x")]);
        assert!(path(&v, "b.z").is_empty());
    }
    #[test]
    fn templates() {
        let v = json!({"t":"<b>Hi</b> &amp; you","n":42,"e":""});
        let p = vars(&[("q", "a b&c")]);
        assert_eq!(fill("https://x/?q={q}&n={q|raw}", &v, &p, true), "https://x/?q=a%20b%26c&n=a b&c");
        assert_eq!(fill("{t|html} {n|pad:5}", &v, &p, false), "Hi & you 00042");
        assert_eq!(fill("https://x/{e}", &v, &p, false), "");
        assert_eq!(fill("{e|or:none}", &v, &p, false), "none");
        assert_eq!(fill_json(r#"{"q":"<q>"}"#, &vars(&[("q", "a\"b")])), r#"{"q":"a\"b"}"#);
    }
    #[test]
    fn formats() {
        assert_eq!(parse(b"a,b\n1,\"x, \"\"y\"\"\"\n", "csv").unwrap(), json!([{"a":"1","b":"x, \"y\""}]));
        let x = parse(b"<f><e id='1'><t>A</t></e><e><t>B <i>c</i></t></e></f>", "xml").unwrap();
        assert_eq!(path(&x, "f.e.*.t").len(), 2);
        assert_eq!(fill("{f.e.1.t}", &x, &BTreeMap::new(), false), "B c");
    }
    #[test]
    fn dates() {
        assert_eq!((day(0), day(20_812)), ("1970-01-01".into(), "2026-12-25".into()));
    }
    #[test]
    fn built_in_files_load() {
        let lib = Library::load(None, false);
        assert!(lib.problems.is_empty(), "{:?}", lib.problems);
        for p in &lib.providers {
            assert!(p.home.starts_with("https://") && p.terms.starts_with("https://") && !p.licence.is_empty(), "{}", p.id);
            for o in &p.op {
                assert!(!o.about.is_empty() && !o.url.is_empty(), "{}.{}", p.id, o.id);
            }
        }
    }
}
