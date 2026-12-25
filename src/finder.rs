//! A site's own search: the index its documentation tool publishes, or the search form on its page.
use crate::read::ReadOpts;
use crate::site::host_of;
use crate::store::Page;
use crate::{App, net::Req, text};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

type Link = (String, String, f32);

impl App {
    /// Pages the site itself suggests for these words. `q` holds stems, `keys` the words as typed.
    pub fn ask_site(&self, page: &Page, q: &[String], keys: &[String], deadline: Instant) -> Vec<Link> {
        let Some((kind, at)) = page.finder.as_deref().and_then(|f| f.split_once(' ')) else { return vec![] };
        let index = |file: &str, read: &dyn Fn(&Value) -> Vec<Link>| {
            let url = format!("{at}{file}");
            let key = format!("index:{url}");
            let body = match self.net.store.raw(&key) {
                Some((b, _)) => b,
                None => match self.net.fetch(&Req::page(&url, deadline)) {
                    Ok(r) => {
                        self.net.store.put_raw(&key, &r.body, 3 * 86_400);
                        r.body
                    }
                    Err(_) => return vec![],
                },
            };
            let (Some(a), Some(b)) = (body.iter().position(|c| *c == b'{'), body.iter().rposition(|c| *c == b'}')) else { return vec![] };
            if a > b { vec![] } else { serde_json::from_slice(&body[a..=b]).map(|v| read(&v)).unwrap_or_default() }
        };
        match kind {
            "sphinx" => index("searchindex.js", &|v| sphinx(v, at, page.url.ends_with(".html") || page.links.iter().filter(|(u, _)| u.starts_with(at) && u.ends_with(".html")).count() > 3, q)),
            "mkdocs" => index("search/search_index.json", &|v| mkdocs(v, at, q)),
            _ => {
                let known: HashSet<&str> = page.links.iter().map(|(u, _)| u.as_str()).collect();
                // Two tries: the words asked, then only the rarest.
                let mut few = keys.to_vec();
                few.sort_by_key(|w| std::cmp::Reverse((text::weight(w) * 100.0) as i32));
                few.truncate(2);
                let few: Vec<String> = keys.iter().filter(|k| few.contains(k)).cloned().collect();
                for words in [keys, &few] {
                    let say: String = url::form_urlencoded::byte_serialize(words.iter().take(8).cloned().collect::<Vec<_>>().join(" ").as_bytes()).collect();
                    let Ok(found) = self.read(&at.replace("{q}", &say), &ReadOpts { max_age: 86_400, whole: false, render: false, deadline }) else { return vec![] };
                    let site = host_of(&page.url);
                    let mut out = vec![];
                    for (u, label) in &found.links {
                        let near = host_of(u) == site || host_of(u).ends_with(&format!(".{site}"));
                        if near && !known.contains(u.as_str()) && label.len() > 3 && *u != found.url && !crate::site::skip_link(u) && !u.contains(&say) {
                            let fit = crate::site::link_score(q, u, label);
                            // The site put it in this order for a reason, but menus come first too.
                            if fit > 0.1 {
                                out.push((u.clone(), label.clone(), 0.25 / (1.0 + out.len() as f32 * 0.15) + 0.75 * fit));
                            }
                        }
                    }
                    if !out.is_empty() || words.len() == few.len() {
                        return out;
                    }
                }
                vec![]
            }
        }
    }
}

fn best(mut all: Vec<Link>) -> Vec<Link> {
    all.sort_by(|a, b| b.2.total_cmp(&a.2));
    all.truncate(8);
    all
}

/// Sphinx publishes every word of a manual with the pages that hold it.
fn sphinx(v: &Value, at: &str, html: bool, q: &[String]) -> Vec<Link> {
    let names: Vec<&str> = v["docnames"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let titles: Vec<&str> = v["titles"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut held: Vec<HashMap<usize, f32>> = vec![HashMap::new(); q.len()];
    for (part, worth) in [("terms", 0.6), ("titleterms", 1.0)] {
        for (word, docs) in v[part].as_object().into_iter().flatten() {
            let s = text::stem(word);
            for (i, t) in q.iter().enumerate() {
                // Its stemmer cuts a little more or less than ours.
                let same = s == *t || (t.len() > 4 && s.len() > 4 && s.len().abs_diff(t.len()) < 3 && (t.starts_with(&s) || s.starts_with(t.as_str())));
                if same {
                    let one = docs.as_u64().into_iter();
                    for d in one.chain(docs.as_array().into_iter().flatten().filter_map(Value::as_u64)) {
                        let w = held[i].entry(d as usize).or_default();
                        *w = w.max(worth);
                    }
                }
            }
        }
    }
    // Settings and functions are listed by name: "sqlite3.Connection" -> [[doc, ...], ...]
    let n = names.len() as f32;
    let rare: Vec<f32> = held.iter().map(|h| if h.is_empty() { 0.0 } else { (n / h.len() as f32).ln_1p() }).collect();
    let most = q.iter().map(|t| text::weight(t)).sum::<f32>().max(0.01);
    let top = rare.iter().sum::<f32>().max(0.01);
    let mut score: HashMap<usize, f32> = HashMap::new();
    for (h, r) in held.iter().zip(&rare) {
        for (d, w) in h {
            *score.entry(*d).or_default() += w * r / top;
        }
    }
    let known: f32 = q.iter().zip(&held).filter(|(_, h)| !h.is_empty()).map(|(t, _)| text::weight(t)).sum::<f32>() / most;
    for (title, places) in v["alltitles"].as_object().into_iter().flatten() {
        let c = text::coverage(q, title);
        if c > 0.3 {
            for d in places.as_array().into_iter().flatten().filter_map(|p| p.get(0)?.as_u64()) {
                *score.entry(d as usize).or_default() += c * 0.5;
            }
        }
    }
    let end = if html { ".html" } else { "/" };
    let link = |d: usize| {
        let name = names.get(d)?;
        let path = if html { format!("{name}{end}") } else { format!("{}{end}", name.trim_end_matches("index").trim_end_matches('/')) };
        Some(format!("{at}{path}"))
    };
    best(score.into_iter().filter_map(|(d, s)| Some((link(d)?, titles.get(d).map(|t| crate::library::strip_html(t)).unwrap_or_default(), s * known))).collect())
}

/// MkDocs publishes the text of every section.
fn mkdocs(v: &Value, at: &str, q: &[String]) -> Vec<Link> {
    let docs: Vec<(&str, String)> =
        v["docs"].as_array().into_iter().flatten().filter_map(|d| Some((d["location"].as_str()?, format!("{} {}", d["title"].as_str().unwrap_or(""), d["text"].as_str().unwrap_or(""))))).collect();
    let texts: Vec<String> = docs.iter().map(|d| d.1.clone()).collect();
    let bm = text::bm25(q, &texts);
    let top = bm.iter().copied().fold(0.01, f32::max);
    let mut pages: HashMap<&str, (f32, usize)> = HashMap::new();
    for (i, (at, t)) in docs.iter().enumerate().filter(|(i, _)| bm[*i] > top * 0.3) {
        let s = 0.4 * bm[i] / top + 0.6 * text::coverage(q, t);
        let e = pages.entry(at.split('#').next().unwrap_or(at)).or_insert((0.0, i));
        if s > e.0 {
            *e = (s, i);
        }
    }
    best(pages.into_iter().map(|(p, (s, i))| (format!("{at}{p}"), docs[i].1.chars().take(80).collect(), s)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn published_indexes_point_to_the_page() {
        let q = text::terms("default retry limit of the uploader");
        let v = serde_json::json!({"docnames":["index","ref/uploader"],"titles":["Home","Uploader"],"terms":{"retri":1,"limit":[0,1],"default":1},"titleterms":{"upload":1},"alltitles":{"Retry limit":[[1,"retry"]]}});
        assert_eq!(sphinx(&v, "https://d.org/", true, &q)[0].0, "https://d.org/ref/uploader.html");
        assert_eq!(sphinx(&v, "https://d.org/", false, &q)[0].0, "https://d.org/ref/uploader/");
        let v = serde_json::json!({"docs":[{"location":"a/","title":"Start","text":"Install it."},{"location":"b/#retry","title":"Uploader","text":"The default retry limit is 5."}]});
        assert_eq!(mkdocs(&v, "https://d.org/", &q)[0].0, "https://d.org/b/");
    }
}
