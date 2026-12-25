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
    Url::parse(url).map(|u| u.path().replace(['/', '-', '_', '.', '+'], " ") + " " + u.query().unwrap_or("")).unwrap_or_default()
}

/// How well a link fits a question, from its words and its address.
pub fn link_score(q: &[String], url: &str, label: &str) -> f32 {
    let both = format!("{label} {}", address_words(url));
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
        Regex::new(r"(?i)\.(png|jpe?g|gif|svg|webp|ico|css|js|zip|gz|xz|tgz|tar|exe|dmg|iso|mp[34]|woff2?|epub|whl|deb|rpm)$|^/(de|fr|es|ja|zh|ko|pt|ru|it|pl|tr|zh-cn|zh-tw|pt-br|es-es|fr-fr|de-de)(/|$)|/(login|signin|signup|register|cart|account|logout)(/|$)").unwrap()
    })
    .is_match(path)
}

/// A sitemap file for one language that is not English.
fn foreign(url: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?i)[/_.-](de|fr|es|ja|zh|ko|pt|ru|it|pl|tr|nl|ar|cs|sv|da|fi|no|id|vi|th|he|hu|uk|ro)([_-](cn|tw|hk|br|pt|es|mx|fr|ca|de|at|ch|jp|kr|it|419|hans|hant))?([/_.-]|$)").unwrap()
    })
    .is_match(url)
}

impl App {
    /// Rank the links on hub pages (and, if they do not fit, the sitemap) for a question.
    pub fn seek(&self, hubs: &[String], q: &[String], keys: &[String], latest: bool, render: bool, keep: usize, deadline: Instant) -> Result<Vec<(String, String, f32)>, (String, Refusal)> {
        let mut found: Vec<(String, String, f32)> = vec![];
        let mut failed = None;
        let mut own = vec![];
        // Names in capitals with underscores are nearly always settings of this kind.
        let mut wide = q.to_vec();
        if q.iter().any(|t| t.contains('_')) {
            wide.extend(["environ", "variabl", "option", "configur"].map(String::from));
        }
        for hub in hubs {
            let mut o = ReadOpts { max_age: 3 * 86_400, whole: false, render, deadline };
            if hub.contains("latest") || hub.contains("news") {
                o.max_age = 6 * 3600;
            }
            match self.read(hub, &o) {
                Ok(p) => {
                    own.push(p.clone());
                    let fit = text::coverage(q, &format!("{} {}", p.title, p.text.chars().take(200_000).collect::<String>()));
                    found.push((p.url.clone(), p.title.clone(), fit * 0.6));
                    let site = host_of(&p.url);
                    let root = site.rsplitn(3, '.').take(2).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(".");
                    let near: Vec<&(String, String)> = p.links.iter().filter(|(u, _)| host_of(u).ends_with(&root) && !skip_link(u)).collect();
                    // Among a site's links, its own name says nothing and a rare word says a lot.
                    let words: Vec<String> = near.iter().map(|(u, l)| format!("{l} {}", address_words(u))).collect();
                    let rare = text::bm25(&wide, &words);
                    let top = rare.iter().copied().fold(0.01, f32::max);
                    let mut versions = 0;
                    for (i, (u, label)) in near.into_iter().enumerate() {
                        let mut fit = link_score(q, u, label);
                        // On a news or release page the first link that names a version is the newest.
                        if latest && versions < 3 && has_version(label) {
                            fit += 1.0 / (1 << versions) as f32;
                            versions += 1;
                        }
                        found.push((u.clone(), label.clone(), fit.max(0.35 * rare[i] / top + 0.6 * fit)));
                    }
                }
                Err(e) => failed = Some((hub.clone(), e)),
            }
        }
        let top = |f: &[(String, String, f32)]| f.iter().map(|x| x.2).fold(0.0, f32::max);
        // The links did not settle it, so ask the site's own search.
        if top(&found) < 0.8 {
            for p in own.iter().filter(|p| p.finder.is_some()).take(2) {
                found.extend(self.ask_site(p, q, keys, deadline));
            }
        }
        if top(&found) < 0.5
            && let Some(hub) = hubs.first()
            && failed.as_ref().is_none_or(|(_, e)| !e.is_no())
        {
            let all: Vec<String> = self.sitemap(hub, 4, 20_000, deadline).into_iter().map(|x| x.0).filter(|u| !skip_link(u)).collect();
            let words: Vec<String> = all.iter().map(|u| address_words(u)).collect();
            let rare = text::bm25(q, &words);
            let top = rare.iter().copied().fold(0.01, f32::max);
            for (i, u) in all.into_iter().enumerate().filter(|(i, _)| rare[*i] > top * 0.6) {
                let s = link_score(q, &u, "");
                found.push((u, String::new(), s.max(0.35 * rare[i] / top + 0.6 * s)));
            }
        }
        if found.is_empty()
            && let Some(f) = failed
        {
            return Err(f);
        }
        found.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.len().cmp(&b.0.len())));
        let mut seen = HashSet::new();
        found.retain(|f| f.2 > 0.05 && seen.insert(f.0.clone()));
        found.truncate(keep);
        Ok(found)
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
        let mut all: Vec<(String, String)> = page.links.into_iter().filter(|(u, _)| host_of(u) == host).collect();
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
                        for (l, _) in &p.links {
                            let inside = host_of(l) == host && (wide || l.starts_with(&folder));
                            if inside && !locale_or_binary(Url::parse(l).map(|u| u.path().to_string()).unwrap_or_default().as_str()) && seen.insert(l.clone()) {
                                queue.push_back((l.clone(), d + 1));
                            }
                        }
                    }
                    pages.push(p);
                }
                Err(e) => {
                    let stop = matches!(e, Refusal::Limited(..));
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
    fn links_rank_by_fit() {
        let q = text::terms("PostgreSQL uuidv7 function");
        assert!(link_score(&q, "https://p/docs/functions-uuid.html", "9.14. UUID Functions") > link_score(&q, "https://p/docs/tutorial.html", "Tutorial"));
    }
}
