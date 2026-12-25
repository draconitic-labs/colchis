//! Wikitext to plain markdown, enough to search and quote an article: headings, prose, lists,
//! table cells and infobox values. References and page furniture are dropped.

/// Templates that carry sources, notices or layout, never facts.
const SKIP: &[&str] = &[
    "cite",
    "citation",
    "sfn",
    "efn",
    "refn",
    "reflist",
    "notelist",
    "r",
    "rp",
    "short description",
    "use ",
    "about",
    "for",
    "main",
    "see also",
    "further",
    "redirect",
    "distinguish",
    "good article",
    "featured article",
    "pp",
    "coord",
    "authority control",
    "portal",
    "commons",
    "wikiquote",
    "clear",
    "anchor",
    "citation needed",
    "cn",
    "webarchive",
    "dead link",
    "isbn",
    "issn",
    "doi",
    "ipa",
    "respell",
    "toc",
    "defaultsort",
    "navbox",
    "harv",
    "better source",
    "dubious",
    "when",
    "who",
    "full citation",
    "in lang",
    "sister",
    "multiple image",
    "blockquote/styles",
];

pub fn plain(src: &str) -> String {
    let s = drop_tags(src);
    let b: Vec<char> = s.chars().collect();
    let mut at = 0;
    let body = run(&b, &mut at, None, 0);
    let mut out = String::with_capacity(body.len());
    for line in body.lines() {
        let l = line.trim();
        let level = l.bytes().take_while(|c| *c == b'=').count();
        if (2..=6).contains(&level) && l.ends_with('=') && l.len() > level * 2 {
            out += &format!("\n{} {}\n\n", "#".repeat(level), l.trim_matches('=').trim());
        } else if l.starts_with("{|") || l.starts_with("|}") || l.starts_with("|-") || l == "|" {
        } else if l.starts_with(['|', '!']) {
            // Table cells: keep what follows any style, one row per line.
            let cells = l[1..].replace("||", "\u{1}").replace("!!", "\u{1}");
            let cells: Vec<&str> = cells.split('\u{1}').map(|c| c.rsplit_once('|').map_or(c, |x| x.1).trim()).filter(|c| !c.is_empty()).collect();
            if !cells.is_empty() {
                out += &format!("- {}\n", cells.join(" | "));
            }
        } else if let Some(r) = l.strip_prefix(['*', '#', ':', ';']) {
            out += &format!("- {}\n", r.trim_start_matches(['*', '#', ':', ';', ' ']));
        } else {
            out += l;
            out.push_str(if l.is_empty() { "\n" } else { "\n\n" });
        }
    }
    let out = out.replace("'''", "").replace("''", "").replace("&nbsp;", " ").replace("&ndash;", "–").replace("&minus;", "-").replace("&thinsp;", " ");
    out.chars().filter(|c| !crate::html::invisible(*c)).collect()
}

/// Remove comments, references and other tags, keeping the words between ordinary tags.
fn drop_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = |close: &str| rest.find(close).map_or(rest.len(), |j| j + close.len());
        let name: String = rest[1..].chars().take(8).take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase();
        let tag_end = end(">");
        let cut = if rest.starts_with("<!--") {
            end("-->")
        } else if ["ref", "gallery", "timeline", "score"].contains(&name.as_str()) && !rest[..tag_end].ends_with("/>") {
            end(&format!("</{name}>"))
        } else if !name.is_empty() || rest.starts_with("</") {
            if name == "br" {
                out.push(' ');
            }
            tag_end
        } else {
            out.push('<');
            1
        };
        rest = &rest[cut..];
    }
    out + rest
}

/// Copy text up to `stop`, resolving links and templates on the way.
fn run(b: &[char], at: &mut usize, stop: Option<&str>, depth: usize) -> String {
    let mut out = String::new();
    let two = |i: usize| (b.get(i).copied(), b.get(i + 1).copied());
    while *at < b.len() {
        match two(*at) {
            (Some('}'), Some('}')) if stop == Some("}}") => {
                *at += 2;
                return out;
            }
            (Some(']'), Some(']')) if stop == Some("]]") => {
                *at += 2;
                return out;
            }
            (Some('{'), Some('{')) if depth < 40 => {
                *at += 2;
                let inner = run(b, at, Some("}}"), depth + 1);
                out += &template(&inner);
            }
            (Some('['), Some('[')) if depth < 40 => {
                *at += 2;
                let inner = run(b, at, Some("]]"), depth + 1);
                let low = inner.to_ascii_lowercase();
                if !["file:", "image:", "category:"].iter().any(|p| low.starts_with(p)) {
                    out += inner.rsplit_once('|').map_or(inner.as_str(), |x| x.1);
                }
            }
            (Some('['), Some('h')) => {
                // [https://address label]
                let end = b[*at..].iter().take(2000).position(|c| *c == ']').unwrap_or(0);
                let inner: String = b[*at + 1..*at + end.max(1)].iter().collect();
                if end > 0 && inner.starts_with("http") {
                    out += inner.split_once(' ').map_or("", |x| x.1);
                    *at += end + 1;
                } else {
                    out.push('[');
                    *at += 1;
                }
            }
            (Some(c), _) => {
                out.push(c);
                *at += 1;
            }
            _ => break,
        }
    }
    out
}

fn template(inner: &str) -> String {
    let mut parts = inner.split('|');
    let name = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    if SKIP.iter().any(|s| name == s.trim() || (s.len() > 3 && name.starts_with(s))) || name.starts_with('#') {
        return String::new();
    }
    let block = inner.contains('\n');
    // Money templates name the currency: {{A$|49.5 million}}, {{GBP|20}}.
    let currency = match name.as_str() {
        "aud" => "A$",
        "usd" | "us dollar" => "US$",
        "gbp" | "pound sterling" => "£",
        "eur" | "euro" => "€",
        "inr" | "indian rupee" => "₹",
        n if n.ends_with(['$', '£', '€', '¥', '₹']) && n.len() < 6 => &name,
        _ => "",
    };
    let mut out = currency.to_uppercase();
    for p in parts {
        let p = p.trim();
        match p.split_once('=') {
            // An infobox: "weight = 211 g" is a fact worth keeping with its label.
            Some((k, v)) if block && k.len() < 40 => {
                if !v.trim().is_empty() {
                    out += &format!("\n* {}: {}", k.trim().replace('_', " "), v.trim().replace('\n', " "));
                }
            }
            Some((k, _)) if k.len() < 25 && k.trim().chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '_') => {}
            _ if p.is_empty() => {}
            _ => {
                if !out.is_empty() && out.len() != currency.len() {
                    out.push(' ');
                }
                out += p;
            }
        }
    }
    if block && !out.is_empty() { out + "\n" } else { out }
}

#[cfg(test)]
mod tests {
    use super::plain;
    #[test]
    fn keeps_facts_and_drops_furniture() {
        let t = plain(
            "{{Short description|x}}{{Infobox aircraft\n| name = Flyer\n| length = {{convert|21|ft|1|in}}\n}}\n'''The [[Wright Flyer|Flyer]]''' flew {{convert|852|ft|m}} for {{AUD|5 million|link=yes}}.<ref>{{cite web|title=Junk}}</ref>\n== First [[flight]] ==\n* one\n* [https://e.com two]\n{| class=wikitable\n! Try !! Feet\n|-\n| 4 || style=x | 852\n|}\n[[File:a.jpg|thumb|cap]]<!-- no -->",
        );
        assert!(t.contains("The Flyer flew 852 ft m for A$5 million.") && t.contains("- name: Flyer") && t.contains("length: 21 ft 1 in"), "{t}");
        assert!(t.contains("## First flight") && t.contains("- two") && t.contains("- 4 | 852"), "{t}");
        assert!(!t.contains("Junk") && !t.contains("thumb") && !t.contains("no -->"), "{t}");
    }
    #[test]
    fn broken_or_hostile_text_ends() {
        plain(&"{{".repeat(50_000));
        plain(&"[[a|{{b".repeat(20_000));
        assert_eq!(plain("a < b & c <ref").trim(), "a < b & c");
    }
}
