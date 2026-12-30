//! Answering a question: pick sources, ask them together, open the best pages, keep the passages
//! that answer, and say where each came from.
use crate::library::{self, Op, Provider};
use crate::net::Refusal;
use crate::read::{ReadOpts, tidy_url};
use crate::site::{Seek, host_of};
use crate::{App, text};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct SearchOpts {
    pub limit: usize,
    /// Only look inside these sites, for example "postgresql.org/docs".
    pub sites: Vec<String>,
    /// Extra source classes to use, such as "paper" or "law".
    pub classes: Vec<String>,
    pub max_tokens: usize,
    pub seconds: u64,
    /// Only results dated on or after this day (yyyy-mm-dd). Undated results are kept and marked.
    pub since: Option<String>,
    /// Run the JavaScript of official pages that are empty without it. Needs Chromium; slower.
    pub render: bool,
}
impl Default for SearchOpts {
    fn default() -> Self {
        SearchOpts { limit: 6, sites: vec![], classes: vec![], max_tokens: 2000, seconds: 15, since: None, render: false }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub date: Option<String>,
    /// Which sources led here.
    pub via: Vec<String>,
    /// "official" for the publisher's own site or API, otherwise empty.
    pub standing: String,
    pub passages: Vec<HitText>,
    #[serde(skip)]
    pub score: f32,
}
#[derive(Debug, Clone, Default, Serialize)]
pub struct HitText {
    pub heading: String,
    pub text: String,
    /// Opens the page at this passage in a browser.
    pub check: String,
}
#[derive(Debug, Clone, Serialize)]
pub struct Miss {
    pub what: String,
    pub code: String,
    pub why: String,
    pub advice: Option<String>,
}
#[derive(Debug, Default, Serialize)]
pub struct Report {
    pub hits: Vec<Hit>,
    pub misses: Vec<Miss>,
    pub asked: Vec<String>,
    /// Share of the question's words found in the best result, 0 to 1. Low means: rephrase.
    pub coverage: f32,
    /// Question words that no result mentions.
    pub missing: Vec<String>,
    /// What was weighed: coverage, whether it names the subject, address.
    pub considered: Vec<String>,
    pub millis: u128,
}

#[derive(Debug, Clone, Default)]
struct Found {
    title: String,
    url: String,
    snippet: String,
    date: Option<String>,
    via: Vec<String>,
    prior: f32,
    /// The snippet is the record itself, so the page need not be opened.
    direct: bool,
    official: bool,
    passages: Vec<text::Passage>,
    opened: bool,
    /// An operation called for this very pattern of question.
    triggered: bool,
    /// Found by following a link, so its failure is not worth reporting.
    linked: bool,
    /// Links worth following from an opened official page.
    next: Vec<(String, String)>,
}

/// Runs of capitalised words or identifiers: the names in a question.
pub fn entities(q: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut run: Vec<&str> = vec![];
    let mut link: Option<&str> = None;
    let flush = |run: &mut Vec<&str>, out: &mut Vec<String>| {
        if !run.is_empty() {
            let s = run.join(" ");
            let s = s.strip_suffix("'s").unwrap_or(&s).to_string();
            if s.len() > 1 && !out.contains(&s) {
                out.push(s);
            }
            run.clear();
        }
    };
    for w in q.split_whitespace() {
        let core = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '+' && c != '#');
        let low = core.to_lowercase();
        let name = core.chars().any(|c| c.is_uppercase()) && !(run.is_empty() && text::is_stop(&low));
        let number = !run.is_empty() && core.starts_with(|c: char| c.is_ascii_digit());
        if name || number {
            if let Some(l) = link.take() {
                run.push(l);
            }
            run.push(core);
            if w.ends_with([',', ';', ':', '?', ')', '.']) {
                flush(&mut run, &mut out);
            }
        } else if !run.is_empty() && link.is_none() && matches!(low.as_str(), "of" | "the" | "for") {
            link = Some(core);
        } else {
            link = None;
            flush(&mut run, &mut out);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Names that end in a model number, as "word number": "iphone 18" from "iPhone 18 Pro".
/// Years are left out, since pages write them apart from the name.
fn models(names: &[String]) -> Vec<String> {
    let year = |w: &str| w.len() == 4 && (w.starts_with("19") || w.starts_with("20"));
    let number = |w: &str| w.starts_with(|c: char| c.is_ascii_digit()) && w.len() <= 5 && !year(w);
    names.iter().flat_map(|n| text::words(n).windows(2).filter(|w| number(&w[1]) && !number(&w[0])).map(|w| w.join(" ")).collect::<Vec<_>>()).collect()
}

/// The question's content words as typed, for keyword APIs.
fn keywords(q: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text::words(q).into_iter().filter(|w| !text::is_stop(w) && !text::is_frame(w) && seen.insert(w.clone())).collect()
}

fn check_link(url: &str, passage: &str) -> String {
    let line = passage.lines().map(|l| l.trim_start_matches(['-', '#', '|', ' ', '>', '*', '…'])).find(|l| l.split_whitespace().count() >= 3).unwrap_or("");
    let words: Vec<&str> = line.split_whitespace().take(6).take_while(|w| !w.contains(['`', '|', '['])).collect();
    if words.len() < 3 {
        return url.to_string();
    }
    format!("{url}#:~:text={}", library::encode(words.join(" ").trim_end_matches(['.', ',', ';', ':'])).replace('-', "%2D"))
}

type Job = Box<dyn FnOnce() -> Vec<Out> + Send>;
enum Out {
    Found(Vec<Found>),
    Miss(Miss),
    /// A way into a site that was shut. Worth saying only when the answer was not found another way.
    Shut(Miss),
    Asked(String),
}

/// Run jobs together and collect what arrives before the deadline. Late work still fills the cache.
/// The number is how many did not finish.
fn gather(jobs: Vec<Job>, deadline: Instant) -> (Vec<Out>, usize) {
    let (tx, rx) = mpsc::channel();
    let mut left = jobs.len();
    for job in jobs {
        let tx = tx.clone();
        let spawned = std::thread::Builder::new().stack_size(4 << 20).spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).unwrap_or_default();
            let _ = tx.send(r);
        });
        if spawned.is_err() {
            left -= 1;
        }
    }
    let mut out = vec![];
    while left > 0 {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(r) => out.extend(r),
            Err(_) => break,
        }
        left -= 1;
    }
    (out, left)
}

/// A question, taken apart for looking inside a site.
#[derive(Clone)]
struct Asked {
    q: Vec<String>,
    keys: Vec<String>,
    latest: bool,
    render: bool,
}

impl App {
    fn miss(&self, what: &str, url: &str, e: &Refusal) -> Miss {
        Miss { what: what.into(), code: e.code().into(), why: e.to_string(), advice: self.advice(url, e) }
    }

    fn ask(&self, p: &Provider, o: &Op, vars: &BTreeMap<String, String>, q: &[String], prior: f32, deadline: Instant) -> Vec<Out> {
        let triggered = prior > 1.2;
        let name = format!("{}.{}", p.id, o.id);
        match self.library.call(&self.net, p, o, vars, if o.long { 500 } else { 8 }, deadline) {
            Ok(mut a) => {
                if o.long {
                    // A whole chapter came back: keep the sections that fit the question.
                    let texts: Vec<String> = a.records.iter().map(|r| format!("{} {}", r.title, r.text)).collect();
                    let scores = text::bm25(q, &texts);
                    let mut at: Vec<usize> = (0..texts.len()).collect();
                    at.sort_by(|x, y| scores[*y].total_cmp(&scores[*x]));
                    a.records = at.into_iter().take(5).map(|i| a.records[i].clone()).collect();
                } else if o.direct && a.records.len() > 1 && a.records.iter().all(|r| r.url == a.records[0].url) {
                    // One table, many rows: a single result that lists them.
                    let rows: Vec<String> = a.records.drain(1..).map(|r| format!("- {}", if r.text.is_empty() { r.title } else { r.text })).collect();
                    a.records[0].text += &format!("\n{}", rows.join("\n"));
                }
                let found = a
                    .records
                    .into_iter()
                    .enumerate()
                    .filter(|(_, r)| !r.url.is_empty() || o.direct)
                    .flat_map(|(i, r)| {
                        let prior = prior * o.weight.unwrap_or(1.0) / (1.0 + i as f32 * 0.25);
                        // The whole document is a second candidate, opened only if it looks useful.
                        let whole = (!r.full.is_empty() && i < 2).then(|| Found {
                            title: r.title.clone(),
                            url: r.full.clone(),
                            snippet: r.text.clone(),
                            date: r.date.clone(),
                            via: vec![name.clone()],
                            prior,
                            ..Default::default()
                        });
                        let record = Found {
                            snippet: if o.direct { library::render(&r) } else { r.text.clone() },
                            title: r.title,
                            url: if r.url.is_empty() { a.request.clone() } else { tidy_url(&r.url) },
                            date: r.date,
                            via: vec![name.clone()],
                            prior,
                            direct: o.direct,
                            opened: o.complete,
                            official: p.primary && triggered,
                            triggered,
                            ..Default::default()
                        };
                        std::iter::once(record).chain(whole)
                    })
                    .collect();
                vec![Out::Asked(name), Out::Found(found)]
            }
            // An empty answer to a guess is not worth reporting; a refusal is.
            Err(Refusal::Missing(..)) => vec![Out::Asked(name)],
            Err(e) => vec![Out::Miss(self.miss(&name, &p.home, &e))],
        }
    }

    fn seek_job(self: &Arc<Self>, hubs: Vec<String>, ask: &Asked, name: String, prior: f32, named: bool, deadline: Instant) -> Job {
        let (app, ask) = (self.clone(), ask.clone());
        Box::new(move || {
            let s = Seek { q: &ask.q, keys: &ask.keys, latest: ask.latest, render: ask.render, named, deadline };
            match app.seek(&hubs, if named { 8 } else { 5 }, &s) {
                Ok((links, shut)) => {
                    let found = links.into_iter().map(|(url, title, s)| Found { url, title, via: vec![name.clone()], prior: prior * (0.3 + s), official: true, ..Default::default() }).collect();
                    let shut = shut.into_iter().map(|(url, e)| {
                        let advice = e.is_no().then(|| "Its own search or lists are closed to automated readers, so only its links and sitemap were used.".to_string());
                        Out::Shut(Miss { advice, ..app.miss(&url, &url, &e) })
                    });
                    [Out::Asked(name), Out::Found(found)].into_iter().chain(shut).collect()
                }
                Err((url, e)) => vec![Out::Miss(app.miss(&url, &url, &e))],
            }
        })
    }

    /// The official website of a named thing: Wikidata's answer when the name truly matches,
    /// otherwise the obvious address, if the page there bears the name.
    fn website(&self, name: &str, deadline: Instant) -> Option<String> {
        let one = name.split(' ').next().unwrap_or("");
        let p = self.library.provider("wikidata")?;
        let op = p.op.iter().find(|o| o.id == "website")?;
        let o = ReadOpts { max_age: 7 * 86_400, whole: false, render: false, deadline };
        let squash = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        let a = self.library.call(&self.net, p, op, &BTreeMap::from([("q".to_string(), name.to_string())]), 5, deadline).ok();
        let records = a.map(|a| a.records).unwrap_or_default();
        // A country's website is its tourist board, which answers nothing about the country.
        let place = |r: &library::Record| {
            ["country", "continent", "planet", "island", "region", "territory", "nation", "sovereign state", "u.s. state", "state of the"].iter().any(|w| r.title.to_lowercase().contains(w))
        };
        if records.iter().any(place) {
            return None;
        }
        let same = |r: &library::Record| r.fields.get("matched").and_then(|m| m.as_str()).is_some_and(|m| m.eq_ignore_ascii_case(name));
        let live = |r: &&library::Record| r.url.starts_with("http") && same(r) && r.fields.get("rank").and_then(|v| v.as_str()) != Some("deprecated");
        let known = records.iter().filter(live).max_by_key(|r| r.fields.get("rank").and_then(|v| v.as_str()) == Some("preferred")).map(|r| r.url.clone());
        // An address that carries the name needs no second opinion. Wikidata can be wrong or stale.
        let bare = squash(name);
        let host = |u: &str| url::Url::parse(u).ok().and_then(|u| u.host_str().map(squash)).unwrap_or_default();
        if known.as_ref().is_some_and(|u| host(u).contains(&squash(one))) || bare.len() < 4 || name.split(' ').count() > 2 {
            return known;
        }
        ["com", "org"].iter().map(|t| format!("https://{bare}.{t}/")).find(|u| self.read(u, &o).is_ok_and(|p| squash(&format!("{} {}", p.title, p.text)).contains(&bare))).or(known)
    }

    pub fn search(self: &Arc<Self>, question: &str, o: &SearchOpts) -> Report {
        let begun = Instant::now();
        let question: String = question.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(600).collect();
        // A named site that asks for a pause between requests gets it, so the search takes longer.
        let pause = |s: &String| url::Url::parse(&tidy_url(s)).ok().and_then(|u| self.net.robots(&u, begun + Duration::from_secs(6)).ok()?.delay).unwrap_or(0.0).min(30.0);
        let slow = o.sites.iter().map(|s| (pause(s), s)).max_by(|a, b| a.0.total_cmp(&b.0)).filter(|x| x.0 > 1.0);
        let seconds = o.seconds.clamp(3, 60).max(slow.map_or(0, |x| (15.0 + 4.0 * x.0).min(45.0) as u64));
        let end = begun + Duration::from_secs(seconds);
        let render = o.render;
        let named = !o.sites.is_empty();
        // Finding the page is most of the work inside a named site.
        let first = begun + Duration::from_secs_f32(seconds as f32 * if named { 0.6 } else { 0.45 });
        let mut q = text::terms(&question);
        // "Who makes X" is only answered by text that names a maker.
        let low = question.to_lowercase();
        if ["who makes", "who made", "who manufactures", "who builds", "who built", "who developed", "who designed", "who created", "who invented"].iter().any(|w| low.contains(w)) {
            q.push("maker".into());
        }
        let latest = [" latest", " newest", " current", " most recent"].iter().any(|w| format!(" {low}").contains(w)) && ["version", "release", "stable"].iter().any(|w| low.contains(w));
        let recent = [" latest", " newest", " current", " most recent", " now ", " today"].iter().any(|w| format!(" {low} ").contains(w));
        let figure = text::wants_figure(&question);
        let keys = keywords(&question);
        let names = entities(&question);
        let asked = Asked { q: q.clone(), keys: keys.clone(), latest, render };
        // "What were Apple's sales" should not make "What" look like a company.
        let bare = question.split(' ').skip_while(|w| text::is_stop(&w.to_lowercase())).collect::<Vec<_>>().join(" ");
        let mut classes = self.atlas.classes(&question);
        classes.extend(o.classes.iter().cloned());
        let fresh = classes.iter().any(|c| c == "fresh" || c == "news");
        let mut jobs: Vec<Job> = vec![];

        // What to ask one service, and a shorter form to fall back on.
        let phrase = |op: &Op| {
            let mut few = keys.clone();
            // Names carry the most, then long words.
            let named = |w: &str| names.iter().any(|n| text::words(n).iter().any(|x| x == w));
            few.sort_by_key(|w| std::cmp::Reverse(((text::weight(w) + if named(w) { 1.0 } else { 0.0 }) * 100.0) as i32));
            few.truncate(3);
            let few = keys.iter().filter(|k| few.contains(k)).cloned().collect::<Vec<_>>().join(" ");
            let say = match op.ask.as_str() {
                "raw" => question.clone(),
                "entity" => match names.iter().max_by_key(|n| n.len()) {
                    Some(n) => n.clone(),
                    None => return None,
                },
                // Any of the words, best fit first. A long question asked whole matches nothing.
                "or" => {
                    let whole = names.iter().filter(|n| n.contains(' ')).map(|n| format!("\"{}\"", text::words(n).join(" ")));
                    whole.chain(keys.iter().take(12).cloned()).collect::<Vec<_>>().join(" OR ")
                }
                "few" if keys.len() > 3 => few.clone(),
                _ => keys.join(" "),
            };
            Some((say, few))
        };

        if o.sites.is_empty() {
            let mut used = HashSet::new();
            for (p, op, vars) in self.library.triggered(&bare) {
                used.insert((p.id.clone(), op.id.clone()));
                let (app, p, op, q) = (self.clone(), p.clone(), op.clone(), q.clone());
                jobs.push(Box::new(move || app.ask(&p, &op, &vars, &q, 1.3, end)));
            }
            let jobs_direct = jobs.len();
            for p in self.library.providers.iter().filter(|p| self.library.ready(p)) {
                for op in p.op.iter().filter(|op| op.classes.iter().any(|c| c == "any" || classes.contains(c))) {
                    if used.contains(&(p.id.clone(), op.id.clone())) {
                        continue;
                    }
                    let main = if op.params.contains_key("q") { "q" } else { continue };
                    let Some((say, few)) = phrase(op) else { continue };
                    if say.is_empty() {
                        continue;
                    }
                    let retry = (op.ask.is_empty() || op.ask == "terms") && keys.len() > 3;
                    let (app, p, op, q) = (self.clone(), p.clone(), op.clone(), q.clone());
                    jobs.push(Box::new(move || {
                        let vars = |s: &str| BTreeMap::from([(main.to_string(), s.to_string())]);
                        let out = app.ask(&p, &op, &vars(&say), &q, 1.0, first);
                        if retry && matches!(out.as_slice(), [Out::Asked(_), Out::Found(f)] if f.is_empty()) {
                            return app.ask(&p, &op, &vars(&few), &q, 0.7, first);
                        }
                        out
                    }));
                }
            }
            let sites = self.atlas.sites(&question);
            for s in sites.iter().take(4) {
                let name = format!("site:{}", s.names[0].replace('\\', ""));
                jobs.push(self.seek_job(s.hubs.clone(), &asked, name, 1.0, false, first));
            }
            // A question that names a company or project: look on its own site.
            if sites.is_empty() && jobs_direct == 0 {
                let mut longest: Vec<&String> = names.iter().filter(|n| n.len() > 2).collect();
                longest.sort_by_key(|n| std::cmp::Reverse(n.len()));
                for n in longest.into_iter().take(1) {
                    let (app, asked, n) = (self.clone(), asked.clone(), n.clone());
                    jobs.push(Box::new(move || match app.website(&n, first) {
                        Some(site) => app.seek_job(vec![site], &asked, format!("website of {n}"), 0.9, false, first)(),
                        None => vec![],
                    }));
                }
            }
            // Hosts that carry everyone's pages do not make a page official.
            let shared = ["github.com", "raw.githubusercontent.com", "en.wikipedia.org", "docs.rs", "huggingface.co"];
            let home: HashSet<String> = sites.iter().flat_map(|s| &s.hubs).map(|h| host_of(h)).filter(|h| !shared.contains(&h.as_str())).collect();
            let (app, terms) = (self.clone(), q.clone());
            jobs.push(Box::new(move || {
                let cover = |t: &str, s: &str| text::coverage(&terms, &format!("{t} {s}"));
                let any = terms.iter().map(|t| format!("\"{}\"", t.replace('"', ""))).collect::<Vec<_>>().join(" OR ");
                let found = app
                    .net
                    .store
                    .search(&any, 12)
                    .into_iter()
                    .filter(|(_, t, s, _, _)| cover(t, s) > 0.7)
                    .take(6)
                    .enumerate()
                    .map(|(i, (url, title, snippet, date, _))| Found {
                        official: home.contains(&host_of(&url)),
                        url,
                        title,
                        snippet,
                        date,
                        via: vec!["read before".into()],
                        prior: 0.8 / (1.0 + i as f32 * 0.25),
                        ..Default::default()
                    })
                    .collect();
                vec![Out::Asked("read before".into()), Out::Found(found)]
            }));
        } else {
            for s in &o.sites {
                let host = host_of(&tidy_url(s));
                for p in self.library.providers.iter().filter(|p| self.library.ready(p) && host_of(&p.home) == host) {
                    for op in p.op.iter().filter(|op| op.params.contains_key("q") && !op.classes.is_empty()) {
                        let Some((say, few)) = phrase(op) else { continue };
                        let (app, p, op, q) = (self.clone(), p.clone(), op.clone(), q.clone());
                        jobs.push(Box::new(move || {
                            let vars = |s: &str| BTreeMap::from([("q".to_string(), s.to_string())]);
                            let out = app.ask(&p, &op, &vars(&say), &q, 1.0, first);
                            if say != few && matches!(out.as_slice(), [Out::Asked(_), Out::Found(f)] if f.is_empty()) { app.ask(&p, &op, &vars(&few), &q, 0.7, first) } else { out }
                        }));
                    }
                }
                jobs.push(self.seek_job(vec![tidy_url(s)], &asked, format!("site:{s}"), 1.0, true, first));
            }
        }

        let mut report = Report::default();
        let (mut shut, mut late) = (vec![], 0);
        let mut pool: Vec<Found> = vec![];
        let mut place: HashMap<String, usize> = HashMap::new();
        let mut take = |outs: Vec<Out>, pool: &mut Vec<Found>, report: &mut Report| {
            for out in outs {
                match out {
                    Out::Asked(a) => report.asked.push(a),
                    Out::Miss(m) => {
                        if !report.misses.iter().any(|x| x.what == m.what) {
                            report.misses.push(m);
                        }
                    }
                    Out::Shut(m) => shut.push(m),
                    Out::Found(list) => {
                        for f in list {
                            let key = f.url.trim_end_matches('/').replacen("http://", "https://", 1).replacen("://www.", "://", 1) + if f.direct { &f.title } else { "" };
                            match place.get(&key) {
                                Some(&i) => {
                                    let old: &mut Found = &mut pool[i];
                                    old.prior = old.prior.max(f.prior) + 0.15;
                                    old.official |= f.official;
                                    old.triggered |= f.triggered;
                                    old.date = old.date.take().or(f.date);
                                    if f.snippet.len() > old.snippet.len() {
                                        old.snippet = f.snippet;
                                    }
                                    if old.title.is_empty() {
                                        old.title = f.title;
                                    }
                                    for v in f.via {
                                        if !old.via.contains(&v) {
                                            old.via.push(v);
                                        }
                                    }
                                }
                                None => {
                                    place.insert(key, pool.len());
                                    pool.push(f);
                                }
                            }
                        }
                    }
                }
            }
        };
        let (outs, n) = gather(jobs, first + Duration::from_millis(300));
        late += n;
        take(outs, &mut pool, &mut report);
        for f in pool.iter_mut().filter(|f| f.opened && f.passages.is_empty()) {
            f.passages = text::best(&f.snippet, &f.title, &q, figure, 4);
        }

        // Open the most promising pages, look at what they say, then follow their best links once.
        let guess = |f: &Found| f.prior * 0.5 + text::coverage(&q, &format!("{} {} {}", f.title, f.snippet, f.url.replace(['/', '-', '_', '.'], " "))) + if f.official { 0.25 } else { 0.0 };
        for round in 0..2 {
            let now = Instant::now();
            if now + Duration::from_secs(1) > end {
                break;
            }
            let done = pool.iter().filter(|f| f.opened || f.direct).map(|f| self.quality(f, &q)).fold(0.0, f32::max);
            if round == 1 && done > 0.92 {
                break;
            }
            let mut order: Vec<usize> = (0..pool.len()).filter(|i| !pool[*i].opened && !pool[*i].direct).collect();
            order.sort_by(|a, b| guess(&pool[*b]).total_cmp(&guess(&pool[*a])));
            let (mut hosts, mut jobs): (HashMap<String, usize>, Vec<Job>) = (HashMap::new(), vec![]);
            for i in order {
                let host = url::Url::parse(&pool[i].url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
                let n = hosts.entry(host).or_default();
                if *n >= (if named { 5 } else { 3 }) || jobs.len() >= if round == 0 { 9 } else { 5 } {
                    continue;
                }
                *n += 1;
                pool[i].opened = true;
                let (app, f, q) = (self.clone(), pool[i].clone(), q.clone());
                let max_age = if fresh { 3600 } else { 7 * 86_400 };
                jobs.push(Box::new(move || {
                    match app.read(&f.url, &ReadOpts { max_age, whole: false, render, deadline: end }) {
                        Ok(p) => {
                            let passages = text::best(&p.text, &p.title, &q, figure, 4);
                            if p.is_shell() && f.official && text::coverage(&q, &p.text) < 0.4 {
                                let why = "The page builds its text with JavaScript, so it could not be searched.".to_string();
                                return vec![Out::Miss(Miss {
                                    what: f.url.clone(),
                                    code: "needs_javascript".into(),
                                    why,
                                    advice: Some("Search again with render set to true, or read it with render.".into()),
                                })];
                            }
                            let next = if f.official {
                                let mut l: Vec<_> = p
                                    .links
                                    .iter()
                                    .map(|(u, t)| (crate::read::bare(u), t))
                                    .map(|(u, t)| (text::coverage(&q, &format!("{t} {}", u.replace(['/', '-', '_', '.'], " "))), u, t))
                                    .filter(|x| x.0 > 0.45 && !crate::site::skip_link(x.1))
                                    .collect();
                                l.sort_by(|a, b| b.0.total_cmp(&a.0));
                                let mut seen = HashSet::new();
                                l.into_iter().filter(|x| seen.insert(x.1)).take(3).map(|(_, u, t)| (u.to_string(), t.clone())).collect()
                            } else {
                                vec![]
                            };
                            let title = if p.title.is_empty() { f.title.clone() } else { p.title };
                            vec![Out::Found(vec![Found {
                                title,
                                date: p.published.or(f.date.clone()),
                                passages,
                                next,
                                snippet: if p.note.is_some() { f.snippet.clone() } else { String::new() },
                                ..f
                            }])]
                        }
                        // A dead or odd link is noise; a refusal by a likely source is news.
                        Err(e) if f.linked || !(e.is_no() || matches!(e, Refusal::Local(_) | Refusal::Timeout(_))) => vec![],
                        Err(e) => vec![Out::Miss(app.miss(&f.url, &f.url, &e))],
                    }
                }));
            }
            let stop = if round == 0 && slow.is_none() { now + (end - now).mul_f32(0.6) } else { end };
            let (outs, n) = gather(jobs, stop);
            late += n;
            let mut fresh_links = vec![];
            for out in outs {
                match out {
                    Out::Found(list) => {
                        for f in list {
                            if let Some(old) = pool.iter_mut().find(|p| p.url == f.url && !p.direct) {
                                fresh_links.extend(f.next.iter().filter(|(u, _)| tidy_url(u) != f.url).map(|(u, t)| Found {
                                    url: tidy_url(u),
                                    title: t.clone(),
                                    via: vec![format!("link from {}", f.url)],
                                    prior: 0.6,
                                    official: host_of(u) == host_of(&f.url),
                                    linked: true,
                                    ..Default::default()
                                }));
                                let snippet = if f.passages.is_empty() { old.snippet.clone() } else { f.snippet.clone() };
                                *old = Found { via: old.via.clone(), snippet, ..f };
                            }
                        }
                    }
                    other => take(vec![other], &mut pool, &mut report),
                }
            }
            take(vec![Out::Found(fresh_links)], &mut pool, &mut report);
        }

        self.finish(&mut report, pool, &q, figure, latest, recent, &names, o);
        let typed = text::words(&question);
        let as_typed = |t: &String| if t == "maker" { "the maker".into() } else { typed.iter().find(|w| text::stem(w) == *t).unwrap_or(t).clone() };
        report.missing = report.missing.iter().map(as_typed).collect();
        if report.hits.is_empty() || report.coverage < 0.6 {
            shut.truncate(3);
            report.misses.extend(shut);
        }
        // A refusal or an empty shell already explains it.
        if report.hits.is_empty() && (report.misses.is_empty() || !report.considered.is_empty()) {
            report.misses.push(self.why_nothing(&report, late, seconds, slow));
        }
        report.millis = begun.elapsed().as_millis();
        report
    }

    /// Finding nothing always comes with the reason.
    fn why_nothing(&self, r: &Report, late: usize, seconds: u64, slow: Option<(f32, &String)>) -> Miss {
        let mut why = match r.considered.first() {
            Some(best) => {
                let near = best.split(' ').next_back().unwrap_or("");
                let lacks = if r.missing.is_empty() { "no passage that fits the question".to_string() } else { format!("no passage that fits; it does not mention {}", r.missing.join(", ")) };
                format!("Weighed {} pages and records. The closest, {near}, has {lacks}.", r.considered.len())
            }
            None if r.asked.is_empty() => "No source could be asked.".to_string(),
            None => format!("Asked {} and got no page whose title, address or link fits the question.", r.asked.join(", ")),
        };
        if late > 0 {
            why += &format!(" {late} {} not finish within {seconds} s.", if late == 1 { "lookup did" } else { "lookups did" });
        }
        if let Some((pause, site)) = slow {
            why += &format!(" {site} asks for {pause:.0} s between requests, so few of its pages were read.");
        }
        let advice = if late > 0 { "Ask again: what arrived late is now cached." } else { "Try the words the publisher would use, or map the site and read the page." };
        Miss { what: "this search".into(), code: if late > 0 { "timeout" } else { "no_match" }.into(), why, advice: Some(advice.into()) }
    }

    /// How well what we hold about a source covers the question.
    fn quality(&self, f: &Found, q: &[String]) -> f32 {
        let body = f.passages.iter().take(2).map(|p| format!("{} {}", p.heading, p.text)).collect::<String>();
        text::coverage(q, &format!("{} {} {body}", f.title, f.snippet))
    }

    fn finish(&self, report: &mut Report, mut pool: Vec<Found>, q: &[String], figure: bool, latest: bool, recent: bool, names: &[String], o: &SearchOpts) {
        if !o.sites.is_empty() {
            // Named sites are a promise: nothing from anywhere else.
            let wanted: Vec<String> = o.sites.iter().filter_map(|s| url::Url::parse(&tidy_url(s)).ok()?.host_str().map(|h| h.trim_start_matches("www.").to_string())).collect();
            pool.retain(|f| url::Url::parse(&f.url).ok().and_then(|u| u.host_str().map(str::to_string)).is_some_and(|h| wanted.iter().any(|w| h == *w || h.ends_with(&format!(".{w}")))));
            pool.iter_mut().for_each(|f| f.official = true);
        }
        if let Some(since) = &o.since {
            pool.retain(|f| f.date.as_ref().is_none_or(|d| d >= since));
        }
        pool.retain(|f| f.direct || !f.passages.is_empty() || f.snippet.len() > 40);
        for f in &mut pool {
            if f.direct && f.snippet.len() < 1800 {
                f.passages = vec![text::Passage { heading: String::new(), text: f.snippet.clone(), score: 1.0, at: 0 }];
            } else if f.passages.is_empty() {
                f.passages = text::best(&f.snippet, &f.title, q, figure, 2);
                if f.passages.is_empty() {
                    f.passages = text::split(&f.snippet, 700).into_iter().take(1).collect();
                }
            }
        }
        let bodies: Vec<String> = pool.iter().map(|f| format!("{} {}", f.title, f.passages.iter().take(2).map(|p| format!("{} {}", p.heading, p.text)).collect::<Vec<_>>().join(" "))).collect();
        let bm = text::bm25(q, &bodies);
        let top = bm.iter().copied().fold(0.01, f32::max);
        // A question about a named thing is not answered by a page that never names it.
        let tokens: Vec<Vec<String>> = names.iter().map(|n| text::terms(n)).filter(|t| !t.is_empty()).collect();
        let models = models(names);
        let on_subject = |f: &Found, cover: f32| {
            // An iPhone 13 says nothing about an iPhone 18.
            if !models.is_empty() {
                let all = f.passages.iter().map(|p| format!("{} {} ", p.heading, p.text)).collect::<String>();
                let said = format!(" {} ", text::words(&format!("{} {} {all}", f.title, f.url.replace(['/', '-', '_', '.'], " "))).join(" "));
                if !models.iter().any(|m| said.contains(&format!(" {m} "))) {
                    return false;
                }
            }
            if tokens.is_empty() {
                return true;
            }
            let head = format!("{} {}", f.title, f.url.replace(['/', '.', '-', '_', '?', '='], " "));
            let body = f.passages.iter().map(|p| format!(" {} {}", p.heading, p.text)).collect::<String>();
            let in_head = tokens.iter().any(|t| text::coverage(t, &head) > 0.6);
            let in_body = tokens.iter().any(|t| text::coverage(t, &format!("{head} {body}")) > 0.6);
            in_head || (in_body && (f.official || cover >= 0.45))
        };
        // Words count only when one passage holds them together; a long page mentions everything.
        let cover: Vec<f32> = pool.iter().map(|f| f.passages.iter().map(|p| text::coverage(q, &format!("{} {} {}", f.title, p.heading, p.text))).fold(0.0, f32::max)).collect();
        // A tracker can lag. It leads only while no publisher's page with a figure is more recent.
        let newer = |t: &Found| latest && pool.iter().any(|f| f.official && f.date > t.date && f.passages.iter().any(|p| text::has_figure(&p.text)));
        // Asked for the latest, a page from years ago is history.
        let year_ago = crate::library::day(crate::store::now() / 86_400 - 400);
        let old = |f: &Found| recent && !f.triggered && f.date.as_ref().is_some_and(|d| *d < year_ago);
        let mut hits: Vec<Hit> = pool
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let score = cover[i]
                    + 0.5 * bm[i] / top
                    + 0.3 * f.prior.min(1.6)
                    + if f.official { 0.2 } else { 0.0 }
                    + if f.triggered && f.official {
                        0.5
                    } else if f.triggered && !newer(f) {
                        0.2
                    } else if latest && f.official && crate::site::has_version(&f.title) {
                        0.5
                    } else {
                        0.0
                    }
                    + if f.opened && !f.passages.is_empty() { 0.1 } else { 0.0 }
                    - if figure && !f.passages.iter().any(|p| text::has_figure(&p.text)) { 0.3 } else { 0.0 }
                    - if f.url.ends_with("llms.txt") { 0.5 } else { 0.0 };
                let score = if old(f) { score / 2.0 } else { score };
                Hit {
                    title: f.title.clone(),
                    url: f.url.clone(),
                    date: f.date.clone(),
                    via: f.via.clone(),
                    standing: if f.official { "official".into() } else { String::new() },
                    score,
                    ..Default::default()
                }
            })
            .collect();
        let mut order: Vec<usize> = (0..hits.len()).collect();
        order.sort_by(|a, b| hits[*b].score.total_cmp(&hits[*a].score));
        let order_first = order.first().copied();
        report.coverage = order.first().map_or(0.0, |i| if pool[*i].triggered { cover[*i].max(0.6) } else { cover[*i] });
        // Leave out what merely shares a word. An empty answer is more useful than a wrong page.
        let floor = (cover.iter().copied().fold(0.0, f32::max) * 0.6).max(0.45);
        report.considered = order.iter().take(25).map(|i| format!("{:.2} {} {}", cover[*i], if on_subject(&pool[*i], cover[*i]) { "on" } else { "off" }, pool[*i].url)).collect();
        order.retain(|i| pool[*i].triggered || (cover[*i] >= (if pool[*i].official { 0.4 } else { floor }) && on_subject(&pool[*i], cover[*i])));
        // Fill the token budget from the top, skipping passages already shown.
        let mut budget = o.max_tokens.max(200);
        let mut shown: Vec<HashSet<String>> = vec![];
        let mut hosts: HashMap<String, usize> = HashMap::new();
        for i in order {
            if report.hits.len() >= o.limit || budget < 60 {
                break;
            }
            let host = url::Url::parse(&hits[i].url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
            let n = hosts.entry(host).or_default();
            if *n >= 3 && o.sites.is_empty() {
                continue;
            }
            let (many, size) = if pool[i].direct && pool[i].passages.len() == 1 && report.hits.len() < 3 {
                (1, 1300)
            } else if report.hits.len() < 2 {
                (3, 750)
            } else {
                (2, 450)
            };
            for p in pool[i].passages.iter().take(many) {
                let t = text::focus(&text::plain(&p.text), q, figure, size);
                let bag: HashSet<String> = text::words(&t).into_iter().collect();
                if shown.iter().any(|s| bag.intersection(s).count() as f32 > 0.85 * bag.len() as f32) {
                    continue;
                }
                let cost = text::tokens(&t) + text::tokens(&p.heading) + 10;
                if cost > budget {
                    continue;
                }
                budget -= cost;
                let check = if pool[i].direct { hits[i].url.clone() } else { check_link(&hits[i].url, &t) };
                hits[i].passages.push(HitText { heading: p.heading.clone(), text: t, check });
                shown.push(bag);
            }
            if !hits[i].passages.is_empty() {
                *n += 1;
                budget = budget.saturating_sub(40);
                report.hits.push(std::mem::take(&mut hits[i]));
            }
        }
        // Name the words of the question that no result mentions, so a near miss is not taken for an answer.
        let said = report.hits.iter().map(|h| format!("{} {}", h.title, h.passages.iter().map(|p| format!("{} {} ", p.heading, p.text)).collect::<String>())).collect::<String>();
        let said = match order_first {
            Some(i) if report.hits.is_empty() => format!("{} {}", pool[i].title, pool[i].passages.iter().map(|p| format!("{} {} ", p.heading, p.text)).collect::<String>()),
            _ => said,
        };
        let idle = text::terms("latest newest current currently recent today now difference between won win wins winner");
        report.missing = q.iter().filter(|t| !idle.contains(t) && text::coverage(std::slice::from_ref(t), &said) == 0.0).cloned().collect();
        // Say no more about failures than helps: the ones that hit likely sources.
        let good = report.coverage > 0.6;
        let mut shells = HashSet::new();
        report.misses.retain(|m| m.code != "needs_javascript" || shells.insert(host_of(&m.what)));
        report.misses.retain(|m| m.code != "not_found" && !(good && m.code == "rate_limited"));
        // Data sources first, then sites that said no, then passing faults.
        report.misses.sort_by_key(|m| {
            if !m.what.contains("://") {
                0
            } else if matches!(m.code.as_str(), "robots_disallow" | "site_refused") {
                1
            } else {
                2
            }
        });
        report.misses.truncate(4);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_names() {
        assert_eq!(entities("What is the latest release of Ollama?"), ["Ollama"]);
        assert_eq!(entities("How long does Costco give you to return electronics?"), ["Costco"]);
        assert_eq!(entities("Who won the 2026 Nobel Prize in Chemistry?"), ["Nobel Prize", "Chemistry"]);
        assert_eq!(entities("Does the Bureau of Labor Statistics publish it?"), ["Bureau of Labor Statistics"]);
        assert_eq!(entities("GeForce RTX 5060 Ti in watts"), ["GeForce RTX 5060 Ti"]);
    }
    #[test]
    fn model_numbers_must_match() {
        let of = |q: &str| models(&entities(q));
        assert_eq!(of("How much does the iPhone 18 Pro weigh?"), ["iphone 18"]);
        assert_eq!(of("Nintendo Switch 2 console battery"), ["switch 2"]);
        assert!(of("Who won the Booker Prize 2026?").is_empty() && of("What is Rust?").is_empty());
    }
    #[test]
    fn check_links_point_at_text() {
        assert_eq!(check_link("https://e.com/a", "- The dragon never slept at all, ever."), "https://e.com/a#:~:text=The%20dragon%20never%20slept%20at%20all");
        assert_eq!(check_link("https://e.com/a", "`x`"), "https://e.com/a");
    }
}
