//! Sites: the atlas of official sources, plus mapping, crawling and finding a page within a site.
use crate::net::{Refusal, Req};
use crate::read::ReadOpts;
use crate::store::Page;
use crate::text;
use crate::{App, library};
use regex::Regex;
use serde::Deserialize;
use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::sync::OnceLock;
use std::time::Instant;
use url::Url;

#[derive(Debug, Deserialize)]
struct AtlasFile {
    classes: std::collections::BTreeMap<String, Vec<String>>,
    site: Vec<Site>,
    advice: Vec<Advice>,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    /// Words in a question that point here.
    pub names: Vec<String>,
    /// Pages whose links lead to the rest of the site.
    pub hubs: Vec<String>,
}
#[derive(Debug, Deserialize)]
struct Advice {
    hosts: Vec<String>,
    say: String,
}

pub struct Atlas {
    classes: Vec<(String, Regex)>,
    sites: Vec<(Regex, Site)>,
    advice: Vec<Advice>,
}

pub fn host_of(u: &str) -> String {
    Url::parse(u).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string())).unwrap_or_default()
}

impl Atlas {
    pub fn load() -> Atlas {
        let text = library::FILES.iter().find(|f| f.0 == "atlas").expect("atlas.toml is built in").1;
        Self::parse(text).expect("atlas.toml is checked by the tests")
    }
    fn parse(text: &str) -> Result<Atlas, String> {
        let f: AtlasFile = toml::from_str(text).map_err(|e| e.to_string())?;
        let re = |words: &[String]| Regex::new(&format!(r"(?i)(?:^|[^\w])(?:{})(?:$|[^\w])", words.join("|"))).map_err(|e| e.to_string());
        let mut a = Atlas { classes: vec![], sites: vec![], advice: f.advice };
        for (k, w) in &f.classes {
            a.classes.push((k.clone(), re(w)?));
        }
        for s in f.site {
            a.sites.push((re(&s.names)?, s));
        }
        Ok(a)
    }
    pub fn classes(&self, q: &str) -> Vec<String> {
        self.classes.iter().filter(|(_, r)| r.is_match(q)).map(|(c, _)| c.clone()).collect()
    }
    pub fn sites(&self, q: &str) -> Vec<&Site> {
        self.sites.iter().filter(|(r, _)| r.is_match(q)).map(|(_, s)| s).collect()
    }
    pub fn advice(&self, host: &str) -> Option<&str> {
        self.advice.iter().find(|a| a.hosts.iter().any(|h| host == h || host.ends_with(&format!(".{h}")))).map(|a| a.say.as_str())
    }
}

pub fn has_version(s: &str) -> bool {
    s.split_whitespace().any(|w| w.trim_start_matches('v').split('.').take(2).filter(|p| !p.is_empty() && p.len() < 5 && p.bytes().all(|b| b.is_ascii_digit())).count() == 2)
}

fn address_words(url: &str) -> String {
    Url::parse(url).map(|u| u.path().replace(['/', '-', '_', '.', '+'], " ") + " " + u.query().unwrap_or("") + " " + &u.fragment().unwrap_or("").replace(['-', '.'], " ")).unwrap_or_default()
}

/// How well a link fits a question, from its words and its address.
pub fn link_score(q: &[String], url: &str, label: &str) -> f32 {
    let mut both = format!("{label} {}", address_words(url));
    // Addresses spell work_mem as work-mem, WORK_MEM or work.mem.
    let flat = url.to_lowercase().replace(['-', '.'], "_");
    let tight = flat.replace('_', "");
    for t in q.iter().filter(|t| t.contains(['_', '.']) && t.starts_with(|c: char| c.is_alphabetic())) {
        if flat.contains(&t.replace('.', "_")) || (t.len() > 6 && tight.contains(&t.replace(['.', '_'], ""))) {
            both += &format!(" {t}");
        }
    }
    let c = text::coverage(q, &both);
    // Prefer short, specific links: a label that says only what was asked beats a sentence.
    let extra = text::terms(label).iter().filter(|t| !q.contains(t)).count() as f32;
    c * (1.0 - (extra * 0.03).min(0.3))
}

pub fn skip_link(url: &str) -> bool {
    locale_or_binary(Url::parse(url).map(|u| u.path().to_string()).unwrap_or_default().as_str())
}

fn locale_or_binary(path: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?i)\.(png|jpe?g|gif|svg|webp|ico|css|js|zip|gz|xz|tgz|tar|exe|dmg|iso|mp[34]|woff2?|epub|whl|deb|rpm)$|^/(de|fr|es|ja|zh|ko|pt|ru|it|pl|tr|el|nl|cs|sv|da|fi|hu|ro|vi|es-es|fr-fr|de-de)(/|$)|/(ar|de|fr|es|ja|ko|pt|ru|tr|pl|pt-br|zh|zh-[a-z]{2,4})/|/(login|signin|signup|register|cart|account|logout)(/|$)").unwrap()
    })
    .is_match(path)
}

/// A sitemap file for one language that is not English.
fn foreign(url: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?i)[/_.-](de|fr|es|ja|zh|ko|pt|ru|it|pl|tr|nl|ar|cs|sv|da|fi|no|id|vi|th|he|hu|uk|ro)([_-](cn|tw|hk|br|pt|es|mx|fr|ca|de|at|ch|jp|kr|it|419|hans|hant))?([/_.-]|$)").unwrap()
    })
    // Only the path: the ".uk" of www.nhs.uk is not a language.
    .is_match(Url::parse(url).map(|u| u.path().to_string()).as_deref().unwrap_or(url))
}

/// Pages that list other pages: indexes, manuals, "A to Z". Higher means likelier to list everything.
fn lists_pages(url: &str, label: &str) -> f32 {
    static R: OnceLock<[(Regex, f32); 3]> = OnceLock::new();
    let r = R.get_or_init(|| {
        [
            (r"(?i)\b(a (to|-) z|a-z|index|genindex|bookindex|dirindex|site ?map|alphabetical|all topics|contents)\b", 1.0),
            (r"(?i)\b(reference|settings|directives|documentation|docs|manual|handbook|glossary|catalog(ue)?|publications|options|commands|variables)\b", 0.7),
            (r"(?i)\b(guides?|topics|help|support|learn|resources|faqs?|services|conditions|policies|products)\b", 0.4),
        ]
        .map(|(p, w)| (Regex::new(p).unwrap(), w))
    });
    // A long label is about one thing.
    if label.split_whitespace().count() > 5 {
        return 0.0;
    }
    let path = Url::parse(url).ok().and_then(|u| u.path().trim_end_matches('/').rsplit('/').next().map(|p| p.replace(['_', '.'], " "))).unwrap_or_default().replace("index html", "");
    if path.split(['-', ' ']).count() > 5 || path.ends_with(" json") || path.ends_with(" xml") {
        return 0.0;
    }
    // A page that fits two kinds of list goes before one that fits a single kind.
    let hits = r.iter().filter(|(p, _)| p.is_match(label) || p.is_match(&path)).map(|(_, w)| *w);
    hits.enumerate().map(|(i, w)| if i == 0 { w } else { w * 0.1 }).sum()
}

/// True when two addresses are the same place in another version or language: /docs/9.1/ and
/// /docs/current/, or /el/2.0/ and /en/6.1/. A version the question names is always welcome.
fn other_edition(base: &str, url: &str, question: &[String]) -> bool {
    static V: OnceLock<Regex> = OnceLock::new();
    static L: OnceLock<Regex> = OnceLock::new();
    let v = V.get_or_init(|| Regex::new(r"^(v?\d{1,2}(\.\d+)*(\.x)?|current|latest|stable|dev|devel|development|nightly|beta|main|master|next)$").unwrap());
    let l = L.get_or_init(|| Regex::new(r"^[a-z]{2}([-_][a-zA-Z]{2,4})?$").unwrap());
    let parts = |u: &str| Url::parse(u).map(|u| u.path().split('/').filter(|p| !p.is_empty()).map(str::to_string).collect::<Vec<_>>()).unwrap_or_default();
    let (a, b) = (parts(base), parts(url));
    a.iter().zip(&b).find(|(x, y)| x != y).is_some_and(|(x, y)| ((v.is_match(x) && v.is_match(y)) || (l.is_match(x) && l.is_match(y))) && !question.contains(&y.trim_start_matches('v').to_string()))
}

type Link = (String, String, f32);

/// What to look for on a site, and how hard.
pub struct Seek<'a> {
    pub q: &'a [String],
    pub keys: &'a [String],
    pub latest: bool,
    pub render: bool,
    /// The user named this site, so its folder is a limit and more pages may be opened.
    pub named: bool,
    pub deadline: Instant,
}

impl App {
    /// Links on one page that may answer, scored for the question.
    fn score_links(&self, p: &Page, s: &Seek) -> Vec<Link> {
        // Names in capitals with underscores are nearly always settings of this kind.
        let mut wide = s.q.to_vec();
        if s.q.iter().any(|t| t.contains('_')) {
            wide.extend(["environ", "variabl", "option", "configur"].map(String::from));
        }
        let site = host_of(&p.url);
        let root = site.rsplitn(3, '.').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(".");
        let near: Vec<&(String, String)> = p.links.iter().filter(|(u, _)| host_of(u).ends_with(&root) && !skip_link(u) && !other_edition(&p.url, u, s.q)).collect();
        // Among a site's links, its own name says nothing and a rare word says a lot.
        let words: Vec<String> = near.iter().map(|(u, l)| format!("{l} {}", address_words(u))).collect();
        let rare = text::bm25(&wide, &words);
        let top = rare.iter().copied().fold(0.01, f32::max);
        let mut versions = 0;
        near.into_iter()
            .enumerate()
            .map(|(i, (u, label))| {
                let mut fit = link_score(s.q, u, label);
                // On a news or release page the first link that names a version is the newest.
                if s.latest && versions < 3 && has_version(label) {
                    fit += 1.0 / (1 << versions) as f32;
                    versions += 1;
                }
                (u.clone(), label.clone(), fit.max(0.35 * rare[i] / top + 0.6 * fit))
            })
            .collect()
    }

    /// Rank a site's pages for a question: the links on its hub pages, its own search, the pages
    /// that list other pages, then its sitemap, stopping when one of them settles it.
    /// The second part says which of these could not be used, and why.
    pub fn seek(&self, hubs: &[String], keep: usize, s: &Seek) -> Result<(Vec<Link>, Vec<(String, Refusal)>), (String, Refusal)> {
        let mut found: Vec<Link> = vec![];
        let (mut failed, mut shut) = (None, vec![]);
        let mut own = vec![];
        let opts = |max_age| ReadOpts { max_age, whole: false, render: s.render, deadline: s.deadline };
        for hub in hubs {
            match self.read(hub, &opts(if hub.contains("latest") || hub.contains("news") { 6 * 3600 } else { 3 * 86_400 })) {
                Ok(p) => {
                    let fit = text::coverage(s.q, &format!("{} {}", p.title, p.text.chars().take(200_000).collect::<String>()));
                    found.push((p.url.clone(), p.title.clone(), fit * 0.6));
                    found.extend(self.score_links(&p, s));
                    own.push(p);
                }
                Err(e) => failed = Some((hub.clone(), e)),
            }
        }
        let top = |f: &[Link]| f.iter().map(|x| x.2).fold(0.0, f32::max);
        // A single plain word fits many pages, so only a page about nothing else settles it.
        let thin = s.q.iter().map(|t| text::weight(t)).sum::<f32>() < 2.0;
        let (enough, poor) = if thin { (0.99, 0.99) } else { (0.8, 0.5) };
        // The links did not settle it, so ask the site's own search.
        if top(&found) < enough {
            for p in own.iter().filter(|p| p.finder.is_some()).take(2) {
                match self.ask_site(p, s.q, s.keys, s.deadline) {
                    Ok(l) => found.extend(l),
                    Err(e) => shut.push(e),
                }
            }
        }
        // Then its lists: "Documentation", "Index", "A to Z". Each one read can point to a better one.
        let mut asked: HashSet<String> = own.iter().filter_map(|p| p.finder.clone()).collect();
        let mut opened: HashSet<String> = own.iter().map(|p| p.url.clone()).collect();
        let mut lists: Vec<Link> = vec![];
        let add = |lists: &mut Vec<Link>, p: &Page| {
            let near = p.links.iter().filter(|(u, _)| host_of(u) == host_of(&p.url) && !skip_link(u) && !other_edition(&p.url, u, s.q));
            lists.extend(near.map(|(u, l)| (crate::read::bare(u).to_string(), l.clone(), lists_pages(u, l))).filter(|x| x.2 > 0.0).map(|(u, l, w)| {
                let fit = link_score(s.q, &u, &l);
                (u, l, w + fit)
            }));
        };
        own.iter().for_each(|p| add(&mut lists, p));
        for _ in 0..if s.named { 4 } else { 1 } {
            if top(&found) >= enough || Instant::now() >= s.deadline {
                break;
            }
            lists.retain(|l| !opened.contains(&l.0));
            let Some(next) = lists.iter().max_by(|a, b| a.2.total_cmp(&b.2).then(b.0.len().cmp(&a.0.len()))).cloned() else { break };
            opened.insert(next.0.clone());
            match self.read(&next.0, &opts(3 * 86_400)) {
                Ok(p) => {
                    opened.insert(p.url.clone());
                    found.extend(self.score_links(&p, s));
                    // A front page often leads to a manual with a search index of its own.
                    if p.finder.is_some() && p.finder.as_ref().is_some_and(|f| asked.insert(f.clone())) && top(&found) < enough {
                        match self.ask_site(&p, s.q, s.keys, s.deadline) {
                            Ok(l) => found.extend(l),
                            Err(e) => shut.push(e),
                        }
                    }
                    add(&mut lists, &p);
                }
                Err(e) if e.is_no() => shut.push((next.0, e)),
                Err(_) => {}
            }
        }
        if top(&found) < poor
            && let Some(hub) = own.first().map(|p| &p.url).or(hubs.first())
            && failed.as_ref().is_none_or(|(_, e)| !e.is_no())
        {
            let all: Vec<String> = self.sitemap(hub, 4, 20_000, s.deadline).into_iter().map(|x| x.0).filter(|u| !skip_link(u) && !other_edition(hub, u, s.q)).collect();
            let words: Vec<String> = all.iter().map(|u| address_words(u)).collect();
            let rare = text::bm25(s.q, &words);
            let top = rare.iter().copied().fold(0.01, f32::max);
            for (i, u) in all.into_iter().enumerate().filter(|(i, _)| rare[*i] > top * 0.6) {
                let fit = link_score(s.q, &u, "");
                // A sitemap covers the whole host. Pages beside the hub are likelier than another product's.
                let near = if u.starts_with(&hub[..hub.rfind('/').map_or(hub.len(), |i| i + 1)]) { 1.0 } else { 0.6 };
                found.push((u, String::new(), near * fit.max(0.35 * rare[i] / top + 0.6 * fit)));
            }
        }
        if found.is_empty()
            && let Some(f) = failed
        {
            return Err(f);
        }
        found.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.len().cmp(&b.0.len())));
        for f in &mut found {
            // The place in the page has done its work; what it says belongs to the label.
            if let Some((page, place)) = f.0.split_once('#').map(|(a, b)| (a.to_string(), b.replace(['-', '.'], " "))) {
                if text::coverage(s.q, &place) > text::coverage(s.q, &f.1) {
                    f.1 = format!("{} {place}", f.1).trim().to_string();
                }
                f.0 = page;
            }
        }
        // A folder the user named is a limit, as long as something is left inside it.
        if s.named
            && let Some(hub) = own.first()
        {
            let folder = &hub.url[..hub.url.rfind('/').map_or(hub.url.len(), |i| i + 1)];
            if folder.matches('/').count() > 3 && found.iter().any(|f| f.0.starts_with(folder) && f.2 > 0.3) {
                found.retain(|f| f.0.starts_with(folder));
            }
        }
        let mut seen = HashSet::new();
        found.retain(|f| f.2 > 0.05 && seen.insert(f.0.clone()));
        found.truncate(keep);
        Ok((found, shut))
    }

    /// Addresses from a site's sitemaps, with their last change where given.
    pub fn sitemap(&self, site: &str, files: usize, max: usize, deadline: Instant) -> Vec<(String, Option<String>)> {
        let Ok(base) = Url::parse(&crate::read::tidy_url(site)) else { return vec![] };
        let robots = self.net.robots(&base, deadline).unwrap_or_default();
        let mut queue: VecDeque<String> = robots.sitemaps.into();
        if queue.is_empty()
            && let Ok(u) = base.join("/sitemap.xml")
        {
            queue.push_back(u.into());
        }
        let (mut out, mut read) = (vec![], 0);
        while let Some(at) = queue.pop_front() {
            if read >= files || out.len() >= max {
                break;
            }
            read += 1;
            let key = format!("sitemap:{at}");
            let body = match self.net.store.raw(&key) {
                Some((b, _)) => b,
                None => {
                    let Ok(r) = self.net.fetch(&Req::page(&at, deadline)) else { continue };
                    let body = if r.body.starts_with(&[0x1f, 0x8b]) {
                        let mut b = vec![];
                        let _ = flate2::read::GzDecoder::new(&r.body[..]).take(50_000_000).read_to_end(&mut b);
                        b
                    } else {
                        r.body
                    };
                    self.net.store.put_raw(&key, &body, 86_400);
                    body
                }
            };
            let t = String::from_utf8_lossy(&body);
            // The plain kind: one address on each line.
            if !t.contains('<') {
                out.extend(t.lines().map(str::trim).filter(|l| l.starts_with("http")).take(max - out.len()).map(|l| (l.to_string(), None)));
            }
            let index = t.contains("<sitemapindex");
            for entry in t.split(if index { "<sitemap>" } else { "<url>" }).skip(1) {
                let tag = |n: &str| {
                    entry.split_once(&format!("<{n}>")).and_then(|(_, r)| r.split_once("</")).map(|(v, _)| library::strip_html(v.trim().trim_start_matches("<![CDATA[").trim_end_matches("]]>")))
                };
                let Some(loc) = tag("loc") else { continue };
                if index {
                    // Other languages repeat the same pages.
                    if !foreign(&loc) {
                        queue.push_back(loc);
                    }
                } else if out.len() < max {
                    out.push((loc, tag("lastmod").and_then(|d| crate::html::iso_date(&d))));
                }
            }
        }
        out
    }

    /// Every address Colchis can find on a site, best match first when `filter` is given.
    pub fn map(&self, site: &str, filter: Option<&str>, limit: usize, deadline: Instant) -> Result<Vec<(String, String)>, Refusal> {
        let start = crate::read::tidy_url(site);
        let page = self.read(&start, &ReadOpts { max_age: 86_400, whole: false, render: false, deadline })?;
        let host = host_of(&page.url);
        let mut seen = HashSet::new();
        let mut all: Vec<(String, String)> = page.links.into_iter().map(|(u, l)| (crate::read::bare(&u).to_string(), l)).filter(|(u, _)| host_of(u) == host).collect();
        all.extend(self.sitemap(&page.url, 12, 50_000, deadline).into_iter().map(|(u, d)| (u, d.map(|d| format!("changed {d}")).unwrap_or_default())));
        all.retain(|(u, _)| seen.insert(u.trim_end_matches('/').to_string()));
        if let Some(f) = filter {
            let q = text::terms(f);
            let mut scored: Vec<(f32, (String, String))> = all.into_iter().map(|x| (link_score(&q, &x.0, &x.1), x)).filter(|x| x.0 > 0.0).collect();
            scored.sort_by(|a, b| b.0.total_cmp(&a.0));
            all = scored.into_iter().map(|x| x.1).collect();
        }
        all.truncate(limit);
        Ok(all)
    }

    /// Read a section of a site page by page. Stays under the starting folder unless `wide`.
    pub fn crawl(&self, start: &str, limit: usize, depth: usize, wide: bool, deadline: Instant) -> (Vec<Page>, Vec<(String, Refusal)>) {
        let start = crate::read::tidy_url(start);
        let host = host_of(&start);
        let folder = start.rsplit_once('/').map(|(a, _)| format!("{a}/")).filter(|f| f.len() > 9).unwrap_or_default();
        let mut queue = VecDeque::from([(start.clone(), 0)]);
        let mut seen = HashSet::from([start]);
        let (mut pages, mut failed) = (vec![], vec![]);
        while let Some((u, d)) = queue.pop_front() {
            if pages.len() >= limit || Instant::now() >= deadline {
                break;
            }
            match self.read(&u, &ReadOpts { max_age: 86_400, whole: false, render: false, deadline }) {
                Ok(p) => {
                    if d < depth {
                        for l in p.links.iter().map(|(l, _)| crate::read::bare(l).to_string()) {
                            let l = &l;
                            let inside = host_of(l) == host && (wide || l.starts_with(&folder));
                            if inside && !locale_or_binary(Url::parse(l).map(|u| u.path().to_string()).unwrap_or_default().as_str()) && seen.insert(l.clone()) {
                                queue.push_back((l.clone(), d + 1));
                            }
                        }
                    }
                    pages.push(p);
                }
                Err(e) => {
                    let stop = matches!(e, Refusal::Limited(..) | Refusal::Shut(..));
                    failed.push((u, e));
                    if stop {
                        break;
                    }
                }
            }
        }
        (pages, failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atlas_is_valid() {
        let a = Atlas::load();
        assert!(a.sites("Who makes it?").is_empty() && !a.sites("WHO salt guideline").is_empty());
        assert!(!a.sites("How do I tune PostgreSQL autovacuum?").is_empty());
        assert!(a.classes("latest version of the tokio crate").contains(&"package".to_string()));
        assert!(a.advice("old.reddit.com").is_some());
        for (_, s) in &a.sites {
            for h in &s.hubs {
                assert!(h.starts_with("https://") && Url::parse(h).is_ok(), "{h}");
            }
        }
    }
    #[test]
    fn editions_and_lists() {
        let q = text::terms("default work_mem");
        for (a, b, other) in [
            ("https://p/docs/current/", "https://p/docs/9.1/x.html", true),
            ("https://p/en/6.1/", "https://p/el/2.0/x/", true),
            ("https://p/docs/current/", "https://p/docs/current/x.html", false),
            ("https://p/", "https://p/en/docs/", false),
            ("https://p/news/", "https://p/docs/9.1/", false),
        ] {
            assert_eq!(other_edition(a, b, &q), other, "{a} {b}");
        }
        assert!(!other_edition("https://p/docs/current/", "https://p/docs/9.1/x.html", &text::terms("work_mem in 9.1")));
        assert!(lists_pages("https://p/en/docs/dirindex.html", "Alphabetical index of directives") > lists_pages("https://p/en/docs/", "documentation"));
        assert!(foreign("https://www.nintendo.com/jp/de/map.xml") && !foreign("https://www.nhs.uk/sitemap-content.xml"));
        assert!(lists_pages("https://p/about.html", "About us") == 0.0);
        assert!(link_score(&q, "https://p/resource.html#GUC-WORK-MEM", "Memory") > link_score(&q, "https://p/ddl-default.html", "Default Values"));
    }
    #[test]
    fn links_rank_by_fit() {
        let q = text::terms("PostgreSQL uuidv7 function");
        assert!(link_score(&q, "https://p/docs/functions-uuid.html", "9.14. UUID Functions") > link_score(&q, "https://p/docs/tutorial.html", "Tutorial"));
    }
}
