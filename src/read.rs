//! Reading one address: from the cache, from an official machine-readable twin, or from the site.
use crate::net::{Refusal, Req};
use crate::store::{Page, now};
use crate::{App, html, library, outside};
use std::time::{Duration, Instant};
use url::Url;

#[derive(Debug, Clone)]
pub struct ReadOpts {
    /// Accept a cached copy up to this many seconds old.
    pub max_age: i64,
    /// Keep the whole page, navigation included.
    pub whole: bool,
    /// If a page turns out to be an empty shell, run its JavaScript in Chromium.
    pub render: bool,
    pub deadline: Instant,
}
impl ReadOpts {
    pub fn new(seconds: u64) -> Self {
        ReadOpts { max_age: 86_400, whole: false, render: false, deadline: Instant::now() + Duration::from_secs(seconds) }
    }
}

/// One address, one spelling: no fragment, no tracking parameters.
pub fn tidy_url(raw: &str) -> String {
    let raw = raw.trim();
    let full = if raw.contains("://") { raw.to_string() } else { format!("https://{raw}") };
    let Ok(mut u) = Url::parse(&full) else { return full };
    u.set_fragment(None);
    let keep: Vec<(String, String)> =
        u.query_pairs().filter(|(k, _)| !k.starts_with("utm_") && !matches!(&**k, "gclid" | "fbclid" | "mc_cid" | "mc_eid" | "igshid")).map(|(a, b)| (a.into(), b.into())).collect();
    if keep.is_empty() {
        u.set_query(None);
    } else if keep.len() != u.query_pairs().count() {
        u.query_pairs_mut().clear().extend_pairs(keep);
    }
    u.into()
}

/// An address without the place inside the page.
pub fn bare(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

/// Links in a Markdown document, each with the rest of its line: in an llms.txt that is what the
/// page is about.
fn text_links(text: &str, base: &url::Url) -> Vec<(String, String)> {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let r = R.get_or_init(|| regex::Regex::new(r"\[([^\]\n]{1,300})\]\(<?([^)\s>]{1,1000})").unwrap());
    let mut out = vec![];
    for line in text.lines() {
        let all: Vec<_> = r.captures_iter(line).collect();
        for c in &all {
            let Some(u) = base.join(&c[2]).ok().filter(|u| matches!(u.scheme(), "http" | "https")) else { continue };
            let about = if all.len() == 1 { line.rsplit_once("):").map_or("", |x| x.1.trim()) } else { "" };
            out.push((u.to_string(), format!("{} {}", &c[1], about.chars().take(300).collect::<String>()).trim().to_string()));
            if out.len() >= 3000 {
                return out;
            }
        }
    }
    out
}

impl App {
    pub fn read(&self, raw: &str, o: &ReadOpts) -> Result<Page, Refusal> {
        let page = self.read_plain(raw, o)?;
        if o.render && page.is_shell() {
            return self.render(raw, o).or(Ok(page));
        }
        Ok(page)
    }

    fn read_plain(&self, raw: &str, o: &ReadOpts) -> Result<Page, Refusal> {
        let asked = tidy_url(raw);
        self.net.check(&asked)?;
        let store = &self.net.store;
        let alias = format!("alias:{asked}");
        let at = store.raw(&alias).map(|(b, _)| String::from_utf8_lossy(&b).into_owned()).unwrap_or_else(|| asked.clone());
        let old = if o.whole { None } else { store.page(&at) };
        if let Some(p) = old.as_ref().filter(|p| now() - p.fetched < o.max_age) {
            return Ok(p.clone());
        }
        // A repository without a plain README.md still has a page.
        if let Some(p) = self.twin(&asked, o).filter(|p| !matches!(p, Err(Refusal::Missing(..)))) {
            if let Ok(p) = &p {
                store.put_page(p);
            }
            return p;
        }
        let mut req = Req::page(&at, o.deadline);
        if let Some(p) = &old {
            req.headers.extend(p.etag.iter().map(|e| ("if-none-match".into(), e.clone())));
            req.headers.extend(p.modified.iter().map(|m| ("if-modified-since".into(), m.clone())));
        }
        let mut got = self.net.fetch(&req)?;
        if got.status == 304
            && let Some(p) = old
        {
            store.touch_page(&at);
            return Ok(Page { fetched: now(), ..p });
        }
        let url = Url::parse(&got.url).map_err(|_| Refusal::BadUrl(got.url.clone()))?;
        let mut page = if got.body.starts_with(b"%PDF") || got.ctype.contains("application/pdf") {
            if got.truncated {
                // A manual can be large. Ask once more with room for it.
                req.max_bytes = 80_000_000;
                got = self.net.fetch(&req)?;
                if got.truncated {
                    return Err(Refusal::Unsupported("The PDF is larger than 80 MB.".into()));
                }
            }
            let left = o.deadline.saturating_duration_since(Instant::now()).max(Duration::from_secs(5));
            let text = outside::pdf(std::mem::take(&mut got.body), left).map_err(Refusal::Unsupported)?;
            let title = text.lines().filter(|l| !l.starts_with('#')).find(|l| l.trim().len() > 5).unwrap_or("PDF").trim().chars().take(200).collect();
            Page { title, text, ..Default::default() }
        } else if got.ctype.contains("html") || (got.ctype.is_empty() && got.body.trim_ascii_start().starts_with(b"<")) {
            let e = html::extract(&html::decode(&got.body, &got.ctype), &url, o.whole);
            let mut p = e.page;
            if e.needs_js {
                p.note = Some(crate::store::SHELL.into());
            }
            p
        } else if got.ctype.starts_with("text/") || ["json", "xml", "yaml", "javascript", "toml"].iter().any(|t| got.ctype.contains(t)) {
            let text: String = html::decode(&got.body, &got.ctype).chars().filter(|c| !html::invisible(*c)).collect();
            let title = text.lines().find_map(|l| l.strip_prefix("# ")).unwrap_or(url.path()).trim().to_string();
            Page { title, links: text_links(&text, &url), text, ..Default::default() }
        } else {
            return Err(Refusal::Unsupported(format!("{} is {}, not a text document.", got.url, got.ctype.split([';', ' ']).next().filter(|t| !t.is_empty()).unwrap_or("an unknown type"))));
        };
        if got.truncated {
            page.note = Some("The document was cut at 12 MB.".into());
        }
        page.url = tidy_url(&got.url);
        page.fetched = now();
        page.etag = got.etag;
        page.published = page.published.or_else(|| got.modified.as_deref().and_then(http_date));
        page.modified = got.modified;
        if page.url != asked {
            store.put_raw(&alias, page.url.as_bytes(), 30 * 86_400);
        }
        if !o.whole {
            store.put_page(&page);
        }
        Ok(page)
    }

    /// Read a page after running its scripts. The plain read comes first, so robots.txt and
    /// refusals count here too.
    pub fn render(&self, raw: &str, o: &ReadOpts) -> Result<Page, Refusal> {
        let plain = self.read_plain(raw, o)?;
        let left = o.deadline.saturating_duration_since(Instant::now()).max(Duration::from_secs(5));
        let html = match outside::rendered(&plain.url, self.net.name(), left) {
            Ok(h) => h,
            // Without a browser there is nothing more to get. With one that failed, the plain text still counts.
            Err(e) if outside::chromium().is_none() || plain.is_shell() => return Err(Refusal::Local(e)),
            Err(e) => return Ok(Page { note: Some(format!("{e} This is the page without JavaScript.")), ..plain }),
        };
        let url = Url::parse(&plain.url).map_err(|_| Refusal::BadUrl(plain.url.clone()))?;
        let page = Page { note: Some("Read after running the page's JavaScript in Chromium.".into()), ..html::extract(&html, &url, o.whole).page };
        if page.text.len() <= plain.text.len() / 2 {
            return Ok(plain);
        }
        self.net.store.put_page(&page);
        Ok(page)
    }

    /// Read through an official API when the address has one.
    fn twin(&self, url: &str, o: &ReadOpts) -> Option<Result<Page, Refusal>> {
        let (p, op, vars) = self.library.twin(url)?;
        let answer = match self.library.call(&self.net, p, op, &vars, 30, o.deadline) {
            Ok(a) => a,
            Err(e) => return Some(Err(e)),
        };
        let first = answer.records.first()?;
        let text = match answer.records.as_slice() {
            [one] => library::render(one),
            many => many.iter().map(|r| format!("## {}\n\n{}\n", r.title, library::render(r))).collect(),
        };
        Some(Ok(Page {
            url: url.to_string(),
            title: first.title.clone(),
            published: first.date.clone(),
            text,
            fetched: answer.fetched,
            note: Some(format!("Read through the {} API: {}", p.title, answer.request)),
            ..Default::default()
        }))
    }

    /// What to try when a site says no. Never a way around the refusal.
    pub fn advice(&self, url: &str, r: &Refusal) -> Option<String> {
        let host = Url::parse(&tidy_url(url)).ok()?.host_str()?.trim_start_matches("www.").to_string();
        if let Some(a) = self.atlas.advice(&host) {
            return Some(a.to_string());
        }
        Some(match r {
            Refusal::Robots(_) | Refusal::Blocked(..) => "Look for the same fact from an official API or another publisher (search again without this site). If the page itself matters, open it in the user's own browser, where they are the reader.".into(),
            Refusal::Login(..) => "Only the user's own signed-in browser can show this page.".into(),
            Refusal::Missing(..) => "Check the address, or map the site to find where the page moved.".into(),
            Refusal::Shut(..) => "Use another source, and leave this one until then: the same goes for other programs on this network.".into(),
            Refusal::Limited(..) | Refusal::Timeout(_) | Refusal::Server(..) => "Try again later, or use another source.".into(),
            _ => return None,
        })
    }
}

/// "Tue, 23 Dec 2026 10:00:00 GMT" to 2026-12-23.
fn http_date(s: &str) -> Option<String> {
    let mut p = s.split_whitespace().skip(1);
    let (d, m, y) = (p.next()?, p.next()?, p.next()?);
    let m = "JanFebMarAprMayJunJulAugSepOctNovDec".find(m).filter(|i| i % 3 == 0)? / 3 + 1;
    html::iso_date(&format!("{y}-{m:02}-{d:0>2}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls_and_dates() {
        assert_eq!(tidy_url("example.com/a?utm_source=x&b=1#c"), "https://example.com/a?b=1");
        assert_eq!(tidy_url("https://example.com/?q=a%20b"), "https://example.com/?q=a%20b");
        assert_eq!(http_date("Wed, 23 Dec 2026 10:00:00 GMT").as_deref(), Some("2026-12-23"));
    }
}

#[cfg(test)]
mod link_tests {
    #[test]
    fn markdown_links_carry_their_description() {
        let base = url::Url::parse("https://e.com/docs/llms.txt").unwrap();
        let l = super::text_links("# Docs\n- [Hooks](hooks.md): Events that can block a tool call\nSee [a](/a) and [b](mailto:x@e.com).", &base);
        assert_eq!(l, [("https://e.com/docs/hooks.md".into(), "Hooks Events that can block a tool call".into()), ("https://e.com/a".to_string(), "a".to_string())]);
    }
}
