//! A site's own search: the index its documentation tool publishes, or the search form on its page.
use crate::read::ReadOpts;
use crate::site::host_of;
use crate::store::Page;
use crate::{
    App,
    net::{Refusal, Req},
    text,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

type Link = (String, String, f32);

impl App {
    /// Pages the site itself suggests for these words. `q` holds stems, `keys` the words as typed.
    /// An error names the address that failed.
    pub fn ask_site(&self, page: &Page, q: &[String], keys: &[String], deadline: Instant) -> Result<Vec<Link>, (String, Refusal)> {
        let Some((kind, at)) = page.finder.as_deref().and_then(|f| f.split_once(' ')) else { return Ok(vec![]) };
        if kind == "form" {
            return self.ask_form(page, at, q, keys, deadline);
        }
        let url = match kind {
            "sphinx" => format!("{at}searchindex.js"),
            "mkdocs" => format!("{at}search/search_index.json"),
            _ => at.to_string(),
        };
        let v = self.index(&url, deadline).map_err(|e| (url.clone(), e))?;
        Ok(match kind {
            "sphinx" => sphinx(&v, at, page.url.ends_with(".html") || page.links.iter().filter(|(u, _)| u.starts_with(at) && crate::read::bare(u).ends_with(".html")).count() > 3, q),
            "mkdocs" => sections(mkdocs(&v), at, q),
            _ => sections(mdbook(&v), at.rsplit_once('/').map_or(at, |x| &at[..x.0.len() + 1]), q),
        })
    }

    /// A search index: JSON, or a script that holds one JSON object.
    fn index(&self, url: &str, deadline: Instant) -> Result<Value, Refusal> {
        let key = format!("index:{url}");
        let body = match self.net.store.raw(&key) {
            Some((b, _)) => b,
            None => {
                let r = self.net.fetch(&Req::page(url, deadline))?;
                self.net.store.put_raw(&key, &r.body, 3 * 86_400);
                r.body
            }
        };
        let text = String::from_utf8_lossy(&body);
        let odd = || Refusal::Unsupported(format!("The search index at {url} is not in a form Colchis can read."));
        let (a, b) = (text.find('{').ok_or_else(odd)?, text.rfind('}').ok_or_else(odd)?);
        let json = text.get(a..=b).ok_or_else(odd)?;
        // JSON.parse('...') holds it as a script string, with its own escapes.
        let plain = if text[..a].ends_with("JSON.parse('") { unquote(json) } else { json.to_string() };
        serde_json::from_str(&plain).map_err(|_| odd())
    }

    /// The results page of a site's own search form.
    fn ask_form(&self, page: &Page, at: &str, q: &[String], keys: &[String], deadline: Instant) -> Result<Vec<Link>, (String, Refusal)> {
        let known: HashSet<&str> = page.links.iter().map(|(u, _)| crate::read::bare(u)).collect();
        // Two tries: the words asked, then only the rarest.
        let mut few = keys.to_vec();
        few.sort_by_key(|w| std::cmp::Reverse((text::weight(w) * 100.0) as i32));
        few.truncate(2);
        let few: Vec<String> = keys.iter().filter(|k| few.contains(k)).cloned().collect();
        let site = host_of(&page.url);
        let mut out: Vec<Link> = vec![];
        for words in [keys, &few] {
            let say: String = url::form_urlencoded::byte_serialize(words.iter().take(8).cloned().collect::<Vec<_>>().join(" ").as_bytes()).collect();
            let found = self.read(&at.replace("{q}", &say), &ReadOpts { max_age: 86_400, whole: false, render: false, deadline }).map_err(|e| (at.split('?').next().unwrap_or(at).to_string(), e))?;
            for (u, label) in &found.links {
                let u = crate::read::bare(u);
                let near = host_of(u) == site || host_of(u).ends_with(&format!(".{site}"));
                if near && !known.contains(u) && label.len() > 3 && u != found.url && !crate::site::skip_link(u) && !u.contains(&say) && !out.iter().any(|o| o.0 == u) {
                    let fit = crate::site::link_score(q, u, label);
                    // The site put it in this order for a reason, but menus come first too.
                    if fit > 0.1 {
                        out.push((u.to_string(), label.clone(), 0.25 / (1.0 + out.len() as f32 * 0.15) + 0.75 * fit));
                    }
                }
            }
            if !out.is_empty() || words.len() == few.len() {
                break;
            }
        }
        Ok(out)
    }
}

/// The content of a single-quoted script string.
fn unquote(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => out.extend(it.next()),
            c => out.push(c),
        }
    }
    out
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
    // Functions and settings are listed by name: "json": [[doc, type, priority, anchor, "dumps"], ...],
    // or {"dumps": [doc, ...]} in older versions.
    for (prefix, list) in v["objects"].as_object().into_iter().flatten() {
        let new = list.as_array().into_iter().flatten().filter_map(|o| Some((o.get(4)?.as_str()?, o.get(0)?.as_u64()?)));
        let old = list.as_object().into_iter().flatten().filter_map(|(k, o)| Some((k.as_str(), o.get(0)?.as_u64()?)));
        for (name, d) in new.chain(old) {
            let full = if prefix.is_empty() { name.to_lowercase() } else { format!("{prefix}.{name}").to_lowercase() };
            if let Some(i) = q.iter().position(|t| t.contains(['.', '_']) && (*t == full || full.ends_with(&format!(".{t}")))) {
                held[i].insert(d as usize, 1.5);
            }
        }
    }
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

/// Every section of a manual as (address, title, text).
type Section<'a> = (&'a str, &'a str, &'a str);
fn mkdocs(v: &Value) -> Vec<Section<'_>> {
    v["docs"].as_array().into_iter().flatten().filter_map(|d| Some((d["location"].as_str()?, d["title"].as_str().unwrap_or(""), d["text"].as_str().unwrap_or("")))).collect()
}
fn mdbook(v: &Value) -> Vec<Section<'_>> {
    let docs = v["index"]["documentStore"]["docs"].as_object();
    let at = |id: &str| v["doc_urls"].get(id.parse::<usize>().ok()?)?.as_str();
    docs.into_iter().flatten().filter_map(|(id, d)| Some((at(id)?, d["breadcrumbs"].as_str().or(d["title"].as_str()).unwrap_or(""), d["body"].as_str().unwrap_or("")))).collect()
}

/// The pages whose sections fit best.
fn sections(docs: Vec<Section>, at: &str, q: &[String]) -> Vec<Link> {
    let texts: Vec<String> = docs.iter().map(|d| format!("{} {}", d.1, d.2)).collect();
    let bm = text::bm25(q, &texts);
    let cover = text::rare_coverage(q, &texts);
    // Words the manual never uses lower every score alike.
    let known = text::coverage(q, &texts.concat());
    let top = bm.iter().copied().fold(0.01, f32::max);
    let mut pages: HashMap<&str, (f32, usize)> = HashMap::new();
    for (i, (at, ..)) in docs.iter().enumerate().filter(|(i, _)| bm[*i] > top * 0.3) {
        let s = known * (0.4 * bm[i] / top + 0.6 * cover[i]);
        let e = pages.entry(crate::read::bare(at)).or_insert((0.0, i));
        if s > e.0 {
            *e = (s, i);
        }
    }
    best(pages.into_iter().map(|(p, (s, i))| (format!("{at}{p}"), texts[i].chars().take(80).collect(), s)).collect())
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
        assert_eq!(sections(mkdocs(&v), "https://d.org/", &q)[0].0, "https://d.org/b/");
        let v = serde_json::json!({"doc_urls":["a.html#start","b.html#retry"],"index":{"documentStore":{"docs":{"0":{"title":"Start","body":"Install it."},"1":{"title":"Uploader","breadcrumbs":"Reference » Uploader","body":"The default retry limit is 5."}}}}});
        assert_eq!(sections(mdbook(&v), "https://d.org/", &q)[0].0, "https://d.org/b.html");
        assert_eq!(unquote(r#"{"a":"it\'s \\"b\\""}"#), r#"{"a":"it's \"b\""}"#);
    }
    #[test]
    fn names_of_functions_find_their_page() {
        let q = text::terms("How do I make up.send_all keep going?");
        for objects in [serde_json::json!({"up":[[1,0,1,"","send_all"]]}), serde_json::json!({"up":{"send_all":[1,0,1,""]}})] {
            let v = serde_json::json!({"docnames":["index","ref/up"],"titles":["Keep going","Module"],"terms":{"keep":[0],"go":[0]},"titleterms":{},"objects":objects});
            assert_eq!(sphinx(&v, "https://d.org/", true, &q)[0].0, "https://d.org/ref/up.html");
        }
    }
}
