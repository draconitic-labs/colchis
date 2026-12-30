//! References in a text: finding them, and comparing each with the work it points to. Plain text
//! in, plain judgement out; nothing here touches the network.
use crate::text;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq)]
pub enum Id {
    Doi(String),
    Arxiv(String),
    Pmid(String),
    Url(String),
}

/// One reference as the text writes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ref {
    /// Its number or key in the list, if it has one.
    pub label: String,
    pub said: String,
    pub ids: Vec<Id>,
    /// Words in quotation marks in the same paragraph, and whether this is the source nearest to them.
    pub quotes: Vec<(String, bool)>,
    /// Which paragraph of the body it stands in; 0 for an entry of the list.
    pub place: usize,
    /// It names a title and authors, so there is something to compare.
    pub full: bool,
}

/// A real work, as an index describes it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Work {
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<i32>,
    pub venue: String,
    pub link: String,
    /// Kind, date and DOI of each later notice, such as a retraction.
    pub notices: Vec<(String, String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Retracted,
    Missing,
    Differs,
    Unsure,
    Found,
}
impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Retracted => "retracted",
            State::Missing => "not found",
            State::Differs => "differs",
            State::Unsure => "not checked",
            State::Found => "found",
        }
    }
}

macro_rules! re {
    ($name:ident, $x:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($x).expect("built-in pattern"));
    };
}
re!(HEADING, r"(?i)^[#*\s]*(?:\d+\.?\s*|[ivx]+\.\s*)?(?:references(?: and notes| cited)?|bibliography|works cited|literature(?: cited)?|reference list|sources)[*:\s]*$");
re!(
    AFTER,
    r"(?i)^[#*\s]*(?:[A-Z]\.?\s+|\d+\.?\s+)?(?:(?:end|foot)?notes[*:\s]*|(?:appendix|appendices|supplementary|acknowledge?ments?|checklist|author contributions|about the authors?)\b[^.]{0,60})$"
);
re!(MARK, r"^\s*(?:\[(?P<a>\d{1,3}|[A-Za-z][\w+&’' .,-]{0,40}\d{2,4}[a-z]?)\]|\((?P<b>\d{1,3})\)|(?P<c>\d{1,3})\.|[-*•‣])(?:\s+(?P<rest>\S.*)|\s*)$");
re!(ENTRY, r"(?m)^\s*@(\w+)\s*[{(]\s*([^,\s]*)\s*,");
re!(DOI, r#"(?i)\b10\.\d{4,9}/[^\s"<>{}|\\^`]+"#);
// DBLP writes an arXiv paper as "CoRR, abs/1409.0473".
re!(ARXIV, r"(?i)(?:\barxiv(?:\.org/(?:abs|pdf|html)/|[:.\s]\s*)|\bCoRR,?\s*abs/)(\d{4}\.\d{4,5}|[a-z-]+(?:\.[a-z]{2})?/\d{7})");
re!(PMID, r"(?i)(?:\bpmid:?\s*|pubmed\.ncbi\.nlm\.nih\.gov/)(\d{4,9})");
re!(URL, r#"(?i)\bhttps?://[^\s"<>\]}|\\^`]+"#);
re!(YEAR, r"\b(1[6-9]\d\d|20\d\d)[a-z]?\b");
re!(QUOTE, r#"[“"]([^“”"]{25,400})[”"]"#);
re!(
    NEW,
    r"^\s*(?:(?:(?:de|du|da|di|del|della|dos|van|von|der|den|ter|ten|la|le|el|al)\s+){0,3}\p{Lu}[\p{L}’'-]+(?:\s(?:(?:de|du|da|di|van|von|der|den|la|le)\s+){0,3}\p{Lu}[\p{L}’'-]+)?,?\s+(?:\p{Lu}\.|\p{Lu}[\p{L}’'-]+|et al|and |& )|\p{Lu}\.\s?(?:\p{Lu}\.\s?)*\p{Lu}[\p{L}’'-]+)"
);

re!(BRITISH, r"([a-z]{2})is(ations?|e|ed|es|ing|ers?)\b");
re!(COLOUR, r"([a-z]{2})our(s|al|ed|ing)?\b");
re!(JOURNAL, r"(?i)\d\s?\(\d+(?:[-–/]\d+)?\)\s?[:,]|\b(?:journal|proceedings|proc\.|conference|trans\.|transactions|arxiv|workshop|symposium)");
// "Barlow, H. in Sensory Communication (ed. Rosenblith, W.) 217–234"
re!(CHAPTER, r"^(?:\p{Lu}[\p{L}’'-]+,?\s(?:\p{Lu}\.[\s-]?){1,4}(?:(?:,|&|and)\s+)?)+(?:et al\.\s+)?in \p{Lu}");
re!(
    GREY,
    r"(?i)\b(?:thesis|dissertation|lecture notes|(?:technical|tech\.?|research) rep(?:ort|\.)|working paper|white paper|manuscript|unpublished|in preparation|personal communication|user(?:'s|’s)? (?:guide|manual)|press release)\b"
);

/// Letters without their marks, in lower case, so that "Šidák" matches "Sidak".
pub fn fold(s: &str) -> String {
    const FROM: &str = "àáâãäåāăąçćčĉċďđèéêëēĕėęěĝğġģĥħìíîïĩīĭįıĵķĺļľŀłñńņňŋòóôõöøōŏőŕŗřśŝşšșţťŧțùúûüũūŭůűųŵýÿŷźżž";
    const TO: &str = "aaaaaaaaacccccddeeeeeeeeegggghhiiiiiiiiijklllllnnnnnooooooooorrrsssssttttuuuuuuuuuuwyyyzzz";
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match (c, FROM.chars().position(|f| f == c)) {
            (_, Some(i)) => out.push(TO.as_bytes()[i] as char),
            ('ß', _) => out.push_str("ss"),
            ('æ', _) => out.push_str("ae"),
            ('œ', _) => out.push_str("oe"),
            ('’' | '‘' | 'ʼ', _) => out.push('\''),
            // PDFs made with TeX often set the mark as a sign of its own: "Rad´o".
            ('\u{300}'..='\u{36f}' | '\u{ad}' | '´' | '¨' | '`' | '¸' | 'ˆ' | 'ˇ' | '˘' | '˙' | '˚' | '˜' | '˝', _) => {}
            _ => out.push(c),
        }
    }
    out
}

/// A title in one spelling, whichever side of the Atlantic it comes from: twice, with its hyphenated
/// words apart and as one, since indexes and authors disagree on both.
fn level(s: &str) -> [String; 2] {
    let mut s = fold(s);
    for (g, name) in [("α", "alpha"), ("β", "beta"), ("γ", "gamma"), ("λ", "lambda"), ("μ", "mu"), ("π", "pi"), ("σ", "sigma"), ("ω", "omega")] {
        s = s.replace(g, name);
    }
    let s = BRITISH.replace_all(&s, "${1}iz$2");
    let s = COLOUR.replace_all(&s, "${1}or$2").replace(['‐', '‑'], "-");
    [s.replace('-', " "), s.replace('-', "")]
}

/// Only letters and digits, for finding a quotation whatever its spacing and punctuation.
pub fn squash(s: &str) -> String {
    fold(s).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Whether a page holds these words, allowing a small difference such as a footnote number.
pub fn holds(page: &str, quote: &str) -> bool {
    // An ellipsis joins two places.
    let parts: Vec<String> = quote.split(['…', '[', ']']).flat_map(|p| p.split("...")).map(squash).filter(|p| p.len() > 8).collect();
    !parts.is_empty()
        && parts.iter().all(|p| {
            if page.contains(p.as_str()) {
                return true;
            }
            let c: Vec<char> = p.chars().collect();
            let bits: Vec<String> = (0..c.len().saturating_sub(11)).step_by(4).map(|i| c[i..i + 12].iter().collect()).collect();
            bits.len() > 4 && bits.iter().filter(|b| page.contains(b.as_str())).count() * 10 >= bits.len() * 9
        })
}

fn trim_id(s: &str) -> &str {
    let mut s = s.trim_end_matches(['.', ',', ';', ':', '\'', '*', '_', '’', '”', '!', '?']);
    // A closing bracket belongs to the address only if it was opened there.
    while let Some(r) = s.strip_suffix([')', ']']).filter(|r| s.matches([')', ']']).count() > r.matches(['(', '[']).count()) {
        s = r.trim_end_matches(['.', ',', ';']);
    }
    s
}

pub fn ids(s: &str) -> Vec<Id> {
    let mut out: Vec<Id> = vec![];
    let mut add = |i: Id| {
        if !out.contains(&i) {
            out.push(i)
        }
    };
    for m in DOI.find_iter(s) {
        let d = trim_id(m.as_str()).trim_end_matches("/full").trim_end_matches("/abstract").trim_end_matches(".pdf").to_lowercase();
        match d.strip_prefix("10.48550/arxiv.") {
            Some(a) => add(Id::Arxiv(a.to_string())),
            None => add(Id::Doi(d)),
        }
    }
    for c in ARXIV.captures_iter(s) {
        add(Id::Arxiv(c[1].to_lowercase()));
    }
    for c in PMID.captures_iter(s) {
        add(Id::Pmid(c[1].to_string()));
    }
    for m in URL.find_iter(s) {
        let u = trim_id(m.as_str());
        // A line break can cut an address short of a usable host.
        let host = u.split('/').nth(2).unwrap_or("");
        if ids_in_address(u) || !host.trim_end_matches('.').contains('.') {
            continue;
        }
        add(Id::Url(u.to_string()));
    }
    out
}
fn ids_in_address(u: &str) -> bool {
    DOI.is_match(u) || ARXIV.is_match(u) || PMID.is_match(u)
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn entry(label: &str, raw: &str) -> Ref {
    // A hyphen at a line's end joins the halves of a word; an address broken there is mended too.
    let mut said = String::new();
    for l in raw.lines().map(str::trim) {
        let word = said.rsplit(' ').next().unwrap_or("");
        let broken = word.contains("://") || word.to_lowercase().contains("doi") || word.starts_with("10.");
        if said.ends_with('-') && l.starts_with(|c: char| c.is_lowercase()) && !broken {
            said.pop();
        } else {
            let cut = broken && said.ends_with(['/', '-', '_', '.']) && l.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit());
            if !cut && !said.is_empty() {
                said.push(' ');
            }
        }
        said += l;
    }
    let said: String = one_line(&said).chars().take(900).collect();
    let bare = URL.replace_all(&said, " ");
    let full = text::words(&DOI.replace_all(&bare, " ")).iter().filter(|w| w.chars().any(char::is_alphabetic)).count() >= 6;
    Ref { label: label.to_string(), ids: ids(&said), full, said, ..Default::default() }
}

/// The entries of a BibTeX file.
fn bibtex(s: &str) -> Vec<Ref> {
    let starts: Vec<_> = ENTRY.captures_iter(s).collect();
    let mut out = vec![];
    for (i, c) in starts.iter().enumerate() {
        if matches!(c[1].to_lowercase().as_str(), "string" | "comment" | "preamble") {
            continue;
        }
        let at = c.get(0).map_or(0, |m| m.end());
        let body = &s[at..starts.get(i + 1).and_then(|n| n.get(0)).map_or(s.len(), |m| m.start())];
        let field = |name: &str| -> String {
            let x = Regex::new(&format!(r"(?ims)(?:^|,)\s*{name}\s*=\s*(.*?)(?:,\s*\n|,\s*[\w-]+\s*=|\}}?\s*\z|\n\s*\}})")).expect("built-in pattern");
            x.captures(body).map(|c| c[1].replace(['{', '}', '"'], "").replace("\\&", "&").replace("~", " ")).map(|v| one_line(&v)).unwrap_or_default()
        };
        let place = [field("journal"), field("booktitle"), field("publisher")].into_iter().find(|v| !v.is_empty()).unwrap_or_default();
        let mut parts = vec![field("author").replace(" and ", ", "), field("title"), place, field("year")];
        parts.extend(
            [("doi", "doi:"), ("eprint", "arXiv:"), ("url", "")]
                .iter()
                .filter_map(|(k, p)| Some(field(k)).filter(|v| !v.is_empty() && (*k != "eprint" || v.contains(['.', '/']))).map(|v| format!("{p}{}", v.trim_start_matches("https://doi.org/")))),
        );
        out.push(entry(&c[2], &parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(". ")));
    }
    out
}

fn number(c: &regex::Captures) -> Option<u32> {
    ["a", "b", "c"].iter().find_map(|k| c.name(k)).and_then(|m| m.as_str().parse().ok())
}

/// Where a numbered list of at least eight entries starts, for papers that give it no heading.
fn run(s: &str) -> Option<usize> {
    let mut at = 0;
    let mut marks = vec![];
    for l in s.split_inclusive('\n') {
        if let Some(n) = MARK.captures(l.trim_end()).as_ref().and_then(number) {
            marks.push((n, at));
        }
        at += l.len();
    }
    let length = |i: usize| marks[i..].iter().fold(0, |n, m| if m.0 == n + 1 { n + 1 } else { n });
    (0..marks.len()).filter(|i| marks[*i].0 == 1).map(|i| (length(i), marks[i].1)).filter(|r| r.0 >= 8).max_by_key(|r| r.0).map(|r| r.1)
}

/// The entries of a list of references.
fn list(s: &str) -> Vec<Ref> {
    let mut any = false;
    let lines: Vec<&str> = s
        .lines()
        .take_while(|l| {
            let end = any && AFTER.is_match(l);
            any |= !l.trim().is_empty();
            !end
        })
        .collect();
    let marks = lines.iter().filter(|l| MARK.is_match(l)).count();
    let mut out: Vec<(String, String)> = vec![];
    let mut empty_before = true;
    let mut last = None;
    for l in lines {
        if l.trim().is_empty() {
            empty_before = true;
            continue;
        }
        // Page breaks and page numbers fall in the middle of entries.
        if l.starts_with("## Page ") || l.trim().chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let was = out.last().map(|e| e.1.as_str()).unwrap_or("");
        let done = (YEAR.is_match(was) || !ids(was).is_empty()) && was.trim_end().ends_with(['.', ')', ']', '/']) | was.trim_end().ends_with(|c: char| c.is_ascii_digit());
        // Numbers rise by one. Any other number at the start of a line belongs to the entry itself.
        let mark = MARK.captures(l).filter(|c| match number(c) {
            Some(n) => last.is_none_or(|p| n > p && n < p + 3),
            None => true,
        });
        if let Some(n) = mark.as_ref().and_then(number) {
            last = Some(n);
        }
        match mark {
            Some(c) if marks > 1 => {
                let label = ["a", "b", "c"].iter().find_map(|k| c.name(k)).map_or("", |m| m.as_str());
                out.push((label.to_string(), c.name("rest").map_or("", |m| m.as_str()).to_string()));
            }
            _ if marks > 1 => match out.last_mut() {
                Some(e) if e.1.len() < 900 => e.1 += &format!("\n{l}"),
                _ => {}
            },
            _ if out.is_empty() || (empty_before && (done || NEW.is_match(l))) || (done && NEW.is_match(l)) => out.push((String::new(), l.trim().to_string())),
            _ => {
                if let Some(e) = out.last_mut().filter(|e| e.1.len() < 900) {
                    e.1 += &format!("\n{l}");
                }
            }
        }
        empty_before = false;
    }
    out.into_iter().map(|(n, t)| entry(&n, &t)).filter(|r| !r.ids.is_empty() || (r.full && (!r.label.is_empty() || YEAR.is_match(&r.said)))).collect()
}

fn at_in(p: &str, id: &Id) -> usize {
    let (Id::Doi(k) | Id::Arxiv(k) | Id::Pmid(k) | Id::Url(k)) = id;
    p.to_ascii_lowercase().find(&k.to_ascii_lowercase()).unwrap_or(0)
}

/// Every reference in a text: the entries of its list, then the links and identifiers in its body.
pub fn references(s: &str) -> Vec<Ref> {
    let s = s.replace("\r\n", "\n");
    if ENTRY.is_match(&s) {
        return bibtex(&s);
    }
    // Several headings can look right, so the one with the longest list under it counts.
    let mut at = 0;
    let mut start: Option<(usize, usize)> = None;
    let mut most = 0;
    for l in s.split_inclusive('\n') {
        at += l.len();
        if HEADING.is_match(l.trim_end()) {
            let n = list(&s[at..]).len();
            if n >= most.max(1) {
                (start, most) = (Some((at - l.len(), at)), n);
            }
        }
    }
    let start = start.or_else(|| run(&s).filter(|a| list(&s[*a..]).len() >= 8).map(|a| (a, a)));
    let (body, mut out) = match start {
        Some((a, b)) => (&s[..a], list(&s[b..])),
        None => (s.as_str(), vec![]),
    };
    if start.is_none() {
        // A bare list: most of what is there reads as an entry.
        let all = list(&s);
        let size: usize = all.iter().map(|r| r.said.len()).sum();
        if all.iter().filter(|r| r.full && YEAR.is_match(&r.said) && NEW.is_match(&r.said)).count() * 2 > all.len() && size * 10 > one_line(&s).len() * 7 {
            return all;
        }
    }
    let blocks = body.split("\n\n").flat_map(|p| if p.lines().filter(|l| MARK.is_match(l)).count() > 1 { p.lines().collect() } else { vec![p] });
    for (place, p) in blocks.map(one_line).enumerate() {
        let here: Vec<(Id, usize)> = ids(&p).into_iter().map(|id| (at_in(&p, &id), id)).map(|(at, id)| (id, at)).collect();
        // A quotation belongs to the source closest to it, on either side.
        let quotes: Vec<(String, usize)> = QUOTE
            .captures_iter(&p)
            .filter(|c| c[1].split_whitespace().count() > 4)
            .filter_map(|c| {
                let m = c.get(0)?;
                let gap = |at: usize| if at >= m.end() { at - m.end() } else { m.start().saturating_sub(at) };
                Some((c[1].trim().to_string(), here.iter().enumerate().min_by_key(|(_, (_, at))| gap(*at))?.0))
            })
            .collect();
        for (i, (id, at)) in here.into_iter().enumerate() {
            let quotes = quotes.iter().map(|(q, n)| (q.clone(), *n == i)).collect();
            if let Some(r) = out.iter_mut().find(|r| r.ids.contains(&id)) {
                (r.quotes, r.place) = (quotes, place + 1);
                continue;
            }
            let from = p[..p.floor_char_boundary(at.saturating_sub(180))].rfind(' ').map_or(0, |i| i + 1);
            let said = format!("{}{}", if from > 0 { "…" } else { "" }, p[from..].chars().take(320).collect::<String>());
            out.push(Ref { said, ids: vec![id], quotes, place: place + 1, ..Default::default() });
        }
    }
    out
}

/// The part of an entry that is most likely its title, for an index that searches titles only.
pub fn title_in(said: &str) -> String {
    let t = title_words(said);
    // "The Organization of Behaviour (Wiley, New York, 1949)", "Positions (A": the bracket is no part of it.
    match t.find(" (").filter(|i| *i > 3 && (!t[*i..].contains(')') || YEAR.is_match(&t[*i..]) || t[*i..].contains(" ed"))) {
        Some(i) => t[..i].to_string(),
        None => t,
    }
}
/// The title for an index of books. Many books are called "Selected Essays", so a short title goes
/// with the first author's name.
pub fn book_in(said: &str) -> String {
    let t = title_in(said);
    let name = re_find(r"^\s*(?:[a-z]{2,3}\s)*(\p{Lu}[\p{L}’'-]+),|^\s*(?:\p{Lu}[\p{L}.’'-]*\s)+?(\p{Lu}[\p{L}’'-]+)(?:\.|,| and | & )", said);
    match name.and_then(|c| c.get(1).or(c.get(2)).map(|m| m.as_str().to_string())) {
        Some(n) if t.split_whitespace().count() < 4 => format!("{t} {n}"),
        _ => t,
    }
}
fn title_words(said: &str) -> String {
    if let Some(c) = QUOTE.captures(said).or_else(|| re_find(r"[“‘]([^“”]{15,300})[”’]", said)) {
        return c[1].trim_end_matches([',', '.']).to_string();
    }
    let s = DOI.replace_all(said, " ").into_owned();
    let s = URL.replace_all(&s, " ").into_owned();
    // "Surname, A. B. (2017). Title. Journal": what follows the year.
    if let Some(m) = Regex::new(r"\(\s*(?:1[6-9]|20)\d\d[a-z]?[^)]{0,20}\)[.,:]?\s+").expect("built-in pattern").find(&s).filter(|m| m.end() < s.len() / 2 + 200) {
        let t = s[m.end()..].split(". ").next().unwrap_or("").trim();
        if t.split_whitespace().count() > 1 {
            return t.trim_end_matches('.').to_string();
        }
    }
    // "A. Surname and B. Surname. Title. In Proceedings": the first sentence that holds an ordinary
    // word, since names have none.
    let parts = || s.split(". ").flat_map(|p| p.split("? ")).map(str::trim).filter(|p| p.split_whitespace().count() > 1 && !p.starts_with("In "));
    let ordinary = |w: &str| w.len() > 3 && w.chars().all(|c| c.is_lowercase() || c == '-' || c == ',') && !matches!(w.trim_end_matches(','), "editors" | "eds" | "with");
    if let Some(t) = parts().find(|p| p.split_whitespace().any(ordinary)) {
        return t.trim_end_matches(['.', ',']).to_string();
    }
    // Otherwise the sentence with the most plain words.
    let plain = |p: &str| p.split_whitespace().filter(|w| w.len() > 1 && w.starts_with(|c: char| c.is_lowercase())).count() * 2 + p.split_whitespace().count();
    let publisher = |p: &str| {
        let p = p.split(" (").next().unwrap_or("");
        YEAR.is_match(p) || ["Press", "University", "Springer", "Wiley", "Association for", "Society", "IEEE"].iter().any(|w| p.contains(w))
    };
    parts().max_by_key(|p| (!publisher(p), plain(p))).unwrap_or("").to_string()
}
fn re_find<'a>(x: &str, s: &'a str) -> Option<regex::Captures<'a>> {
    Regex::new(x).expect("built-in pattern").captures(s)
}

/// How much of a real title the text gives, from 0 to 1. Leaving out a subtitle is fine.
pub fn title_match(said: &str, title: &str) -> f32 {
    let said = level(said).join(" ");
    let one = |title: &String| {
        let title = title.trim_start_matches("retracted:").trim_start_matches("retracted article:").trim_start_matches("withdrawn:");
        let all = text::coverage(&text::terms(title), &said);
        let head = title.split([':', '?']).next().unwrap_or("");
        let t = text::terms(head);
        let short = if t.len() >= 3 { text::coverage(&t, &said) } else { 0.0 };
        // Stop words alone ("It", "Us") leave nothing to weigh.
        let same = squash(&said).contains(&squash(title)) && !title.is_empty();
        if same { 1.0 } else { all.max(short) }
    };
    level(title).iter().map(one).fold(0.0, f32::max)
}

/// How much of the entry's own title the work's title has, from 0 to 1.
fn back(said: &str, title: &str) -> f32 {
    let own = title_in(said);
    let title = level(title).join(" ");
    if own.is_empty() { 1.0 } else { level(&own).iter().map(|o| text::coverage(&text::terms(o), &title)).fold(0.0, f32::max) }
}
/// Whether this is the title of the book or proceedings that the entry stands in.
fn holder(said: &str, title: &str) -> bool {
    text::terms(title).len() > 1 && [". In ", ". In: ", ", in ", "” In "].iter().filter_map(|m| said.split_once(m)).any(|(_, p)| squash(&level(p)[1]).contains(&squash(&level(title)[1])))
}

fn author_named(said: &str, w: &Work) -> bool {
    let said = fold(said);
    let words: Vec<&str> = said.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-').collect();
    w.authors.iter().take(12).any(|a| {
        let a = fold(a);
        // The family name comes last, or first before a comma.
        let family = a.split(',').next().unwrap_or("").split_whitespace().last().unwrap_or("");
        // Indexes misspell names too, so one slip is forgiven in a longer one.
        family.len() > 1 && (words.contains(&family) || said.contains(&a) || (family.len() > 4 && words.iter().any(|w| text::near(w, family))))
    })
}

/// Whether an identifier led to a work other than the one the text describes.
pub fn other(r: &Ref, w: &Work) -> bool {
    r.full && title_match(&r.said, &w.title) < 0.45
}

/// Compare what a text says about a work with the work itself.
pub fn judge(r: &Ref, w: &Work) -> (State, String) {
    if let Some((kind, date, doi)) = w.notices.iter().find(|n| matches!(n.0.as_str(), "retraction" | "withdrawal" | "removal")) {
        return (State::Retracted, format!("{} {date}, see https://doi.org/{doi}", if kind == "retraction" { "Retracted" } else { "Withdrawn" }));
    }
    if fold(&w.title).starts_with("retracted") || fold(&w.title).starts_with("withdrawn") {
        return (State::Retracted, "The publisher marks it as retracted.".into());
    }
    let mut notes = vec![];
    if let Some((_, date, doi)) = w.notices.iter().find(|n| n.0 == "expression_of_concern") {
        notes.push(format!("The journal published an expression of concern {date}, https://doi.org/{doi}."));
    }
    if !r.full {
        return (State::Found, notes.join(" "));
    }
    let t = title_match(&r.said, &w.title);
    let by = author_named(&r.said, w);
    if other(r, w) {
        return (State::Differs, format!("The identifier belongs to another work{}.", if by { " by one of these authors" } else { "" }));
    }
    if back(&r.said, &w.title) < 0.6 && holder(&r.said, &w.title) {
        return (State::Unsure, "The indexes have the book it is in, but not this chapter. Look for the chapter itself.".into());
    }
    let mut state = State::Found;
    if t < 0.7 {
        state = State::Differs;
        notes.push("The title is different.".into());
    }
    if !by && !w.authors.is_empty() {
        state = State::Differs;
        notes.push(format!("The authors are {}.", names(&w.authors)));
    }
    let years: Vec<i32> = YEAR.captures_iter(&URL.replace_all(&DOI.replace_all(&r.said, " "), " ")).filter_map(|c| c[1].parse().ok()).collect();
    if let Some(y) = w.year.filter(|y| !years.is_empty() && years.iter().all(|s| (s - y).abs() > 1)) {
        notes.push(format!("The index dates it {y}."));
    }
    (state, notes.join(" "))
}

pub fn names(a: &[String]) -> String {
    match a {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, ..] => format!("{one} and {} others", a.len() - 1),
    }
}

/// The work an entry without an identifier most likely means, if any of these is it.
pub fn pick<'a>(r: &Ref, found: &'a [Work]) -> Option<&'a Work> {
    let score = |w: &Work| {
        let t = title_match(&r.said, &w.title);
        let short = text::terms(&w.title).len() < 3;
        let by = author_named(&r.said, w);
        let year = w.year.is_some_and(|y| r.said.contains(&y.to_string()));
        // The words of a title also turn up scattered over an entry by chance, and so does a publisher's
        // name. Without one of its authors, the title must stand where the entry has its own.
        let written = squash(&level(&title_in(&r.said))[1]).contains(&squash(&level(w.title.split(':').next().unwrap_or(""))[1]));
        if t < 0.75 || (!by && (short || !written)) {
            return 0.0;
        }
        // The same author may have written something with a similar or a shorter title. Then the
        // entry's own title has more in it than the work's, or the year is another one.
        let back = back(&r.said, &w.title);
        let start = |s: &str| squash(&level(s.split([':', '?', '.']).next().unwrap_or(""))[1]);
        let same = start(&title_in(&r.said)) == start(&w.title);
        let enough = if year || w.year.is_none() || !YEAR.is_match(&r.said) { by || back >= 0.6 } else { same || back >= 0.85 };
        if !enough {
            return if holder(&r.said, &w.title) { 0.1 } else { 0.0 };
        }
        t + back + if by { 1.0 } else { 0.0 } + if year { 0.3 } else { 0.0 }
    };
    found.iter().map(|w| (score(w), w)).filter(|x| x.0 > 0.0).max_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1)
}

/// The indexes that could have an entry without an identifier, in the order to ask them. OpenAlex
/// comes last because it allows an address about a hundred searches a day.
pub fn indexes(said: &str) -> Vec<&'static str> {
    let old = YEAR.captures_iter(said).filter_map(|c| c[1].parse::<i32>().ok()).max().is_some_and(|y| y < 1991);
    let mut out = vec!["crossref"];
    out.extend((!old).then_some("arxiv"));
    out.extend((!JOURNAL.is_match(said)).then_some("books"));
    out.push("openalex");
    out
}

/// What to say of an entry that none of the indexes has.
pub fn absent(r: &Ref) -> (State, &'static str) {
    if CHAPTER.is_match(&r.said) {
        (State::Unsure, "The entry gives no title for the chapter, so there is nothing to look up.")
    } else if GREY.is_match(&r.said) {
        (State::Unsure, "Not in the indexes, which hold few theses, reports and notes. Look for the work itself.")
    } else {
        (State::Missing, "No index has a work with this title and these authors.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn work(title: &str, authors: &[&str], year: i32) -> Work {
        Work { title: title.into(), authors: authors.iter().map(|a| a.to_string()).collect(), year: Some(year), ..Default::default() }
    }
    #[test]
    fn numbered_list_across_lines() {
        let s = "As shown in [1].\n\nReferences\n[1] J. Jumper, R. Evans, et al. Highly accurate protein struc-\nture prediction with AlphaFold. Nature 596, 2021. https://doi.org/10.1038/\ns41586-021-03819-2\n[2] A. Vaswani et al. Attention is all you need. arXiv:1706.03762, 2017.\n\nA Appendix\n[3] not a reference 1999 at all, only a line of the appendix";
        let r = references(s);
        assert_eq!(r.len(), 2, "{r:#?}");
        assert_eq!(r[0].label, "1");
        assert!(r[0].said.contains("structure prediction"));
        assert_eq!(r[0].ids, [Id::Doi("10.1038/s41586-021-03819-2".into())]);
        assert_eq!(r[1].ids, [Id::Arxiv("1706.03762".into())]);
    }
    #[test]
    fn lists_without_a_heading_and_labels_on_their_own_line() {
        let s = format!("Text of the paper.\n{}", (1..10).map(|i| format!("{i}. Smith, A. A study of thing number {i} in some depth. J. Things\n12. 34-56 (200{i}).\n")).collect::<String>());
        let r = references(&s);
        assert_eq!((r.len(), r[8].label.as_str()), (9, "9"), "{r:#?}");
        let r = references(
            "References\n[And92]\n\nJean-Marc Andreoli. Logic programming with\nfocusing proofs. Journal, 1992.\n\n[CP02]\n\nIliano Cervesato. A linear logical framework. Information, 2002.\n",
        );
        assert_eq!((r.len(), r[1].label.as_str()), (2, "CP02"), "{r:#?}");
        assert!(author_named("d. k. hsiao. will the real", &work("", &["David K. Hsaio"], 1982)));
    }
    #[test]
    fn author_year_list_without_marks() {
        let s = "# References\nHochreiter, S., & Schmidhuber, J. (1997). Long short-term memory. Neural\ncomputation, 9(8), 1735-1780.\nLeCun, Y., Bengio, Y., & Hinton, G. (2015). Deep learning. Nature, 521(7553),\n436-444.\n";
        let r = references(s);
        assert_eq!(r.len(), 2, "{r:#?}");
        assert_eq!(title_in(&r[0].said), "Long short-term memory");
        let t = "Sainbayar Sukhbaatar, Arthur Szlam, and Rob Fergus. End-to-end memory networks. In C. Cortes, N. D. Lawrence, and R. Garnett, editors, Advances in Neural Information Processing Systems 28, 2015.";
        assert_eq!(title_in(t), "End-to-end memory networks");
        let near = [work("Learning Structured Text Representations", &["Yang Liu"], 2018)];
        assert_eq!(pick(&entry("", "Yoon Kim. Structured attention networks. In International Conference on Learning Representations, text, 2017."), &near), None);
    }
    #[test]
    fn bibtex_and_links() {
        let r = references("@article{he2016,\n  title={Deep {R}esidual Learning},\n  author={He, Kaiming and Zhang, Xiangyu},\n  year={2016},\n  doi={10.1109/CVPR.2016.90}\n}\n");
        assert_eq!((r[0].label.as_str(), &r[0].ids[0]), ("he2016", &Id::Doi("10.1109/cvpr.2016.90".into())));
        assert!(r[0].said.contains("Deep Residual Learning"), "{}", r[0].said);
        let r = references("The page says \"the quick brown fox jumps over it\" ([source](https://e.com/a_(b))).");
        assert_eq!(r[0].ids, [Id::Url("https://e.com/a_(b)".into())]);
        let q = "the quick brown fox jumps over it";
        assert_eq!(r[0].quotes, [(q.to_string(), true)]);
        assert!(holds(&squash("… The quick, brown fox\njumps over it."), q) && !holds(&squash("Nothing of the kind stands here."), q));
        let r = references("One says \"a first remark of some length here\" (https://a.org/1). Two says \"a second remark of some length here\" (https://b.org/2).");
        assert_eq!((r[0].quotes[0].1, r[0].quotes[1].1, r[1].quotes[1].1), (true, false, true), "{r:#?}");
    }
    #[test]
    fn judges() {
        let real = work("Highly accurate protein structure prediction with AlphaFold", &["John Jumper", "Richard Evans"], 2021);
        let r = |s: &str| entry("", s);
        assert_eq!(judge(&r("Jumper J, et al. Highly accurate protein structure prediction with AlphaFold. Nature 2021."), &real), (State::Found, String::new()));
        assert_eq!(judge(&r("Smith A, Doe B. Highly accurate protein structure prediction with AlphaFold. Nature 2021."), &real).0, State::Differs);
        assert_eq!(judge(&r("Jumper J. Learning to fold rivers: sediment transport with neural networks. Nature 2021."), &real).0, State::Differs);
        assert!(judge(&r("Jumper J, et al. Highly accurate protein structure prediction with AlphaFold. Nature 2016."), &real).1.contains("2021"));
        let gone = Work { notices: vec![("retraction".into(), "2010-02-06".into(), "10.1/x".into())], ..real.clone() };
        assert_eq!(judge(&r("10.1038/s41586-021-03819-2"), &gone).0, State::Retracted);
        assert!(pick(&r("Jumper J, et al. (2021). Highly accurate protein structure prediction with AlphaFold."), &[work("Protein design", &["X Y"], 2020), real]).is_some());
        assert_eq!(fold("Šidák Łukasz, Rad´o, G¨odel"), "sidak lukasz, rado, godel");
    }
    #[test]
    fn one_title_in_two_spellings() {
        for (said, title) in [
            (
                "Bell, A. J. & Sejnowski, T. J. An information maximisation approach to blind separation and blind de-convolution. Neural Comput. 7, 1129–1159 (1995).",
                "An Information-Maximization Approach to Blind Separation and Blind Deconvolution",
            ),
            (
                "Tschacher, W. & Haken, H. Intentionality in nonequilibrium systems? The functional aspects of selforganised pattern formation. New Ideas Psychol. 25, 1–15 (2007).",
                "Intentionality in non-equilibrium systems? The functional aspects of self-organized pattern formation",
            ),
            ("Tom Melham. A mechanized theory of the picalculus in HOL. Nordic Journal of Computing, 1(1):50–76, 1995.", "A Mechanized Theory of the π-Calculus in HOL"),
            ("Hebb, D. O. The Organization of Behaviour (Wiley, New York, 1949).", "The Organization of Behavior"),
        ] {
            assert!(title_match(said, title) > 0.9, "{title}: {}", title_match(said, title));
        }
        assert_eq!(title_in("Hebb, D. O. The Organization of Behaviour (Wiley, New York, 1949)."), "The Organization of Behaviour");
        assert_eq!(book_in("Berger, J. (2001). Selected Essays. New York: Vintage."), "Selected Essays Berger");
        assert_eq!(book_in("John H. Reppy. Concurrent Programming. Cambridge University Press, 1999."), "Concurrent Programming Reppy");
        assert_eq!(title_in("Derrida, J. (1981). Positions (A. Bass, Trans.). Chicago: Chicago University Press."), "Positions");
        assert_eq!(
            title_in("Gibson-Graham, J. K. (1996), The End of Capitalism (As We Knew It): A Feminist Critique. Oxford: Blackwell."),
            "The End of Capitalism (As We Knew It): A Feminist Critique"
        );
    }
    #[test]
    fn the_same_authors_wrote_more_than_one_work() {
        let r = entry("1", "Berridge, K. C. The debate over dopamine’s role in reward: the case for incentive salience. Psychopharmacology 191, 391–431 (2007).");
        let older = work("What is the role of dopamine in reward: hedonic impact, reward learning, or incentive salience?", &["Berridge", "Robinson"], 1998);
        let meant = work("The debate over dopamine's role in reward: the case for incentive salience", &["Berridge"], 2006);
        assert!(pick(&r, std::slice::from_ref(&older)).is_none());
        assert_eq!(pick(&r, &[older, meant.clone()]), Some(&meant));
        let r = entry("2", "Fletcher, P. C. & Frith, C. D. Perceiving is believing: a Bayesian approach to explaining the positive symptoms of schizophrenia. Nature Rev. Neurosci. 10, 48–58 (2009).");
        assert!(pick(&r, &[work("Positive Symptoms of Schizophrenia", &["Frith"], 1989)]).is_none());
        // A later edition of the book is still the book.
        let r = entry("3", "Schumpeter, J. (1942). Capitalism, Socialism and Democracy. Cambridge, MA: Harvard University Press.");
        assert!(pick(&r, &[work("Capitalism, Socialism and Democracy", &["Schumpeter"], 2013)]).is_some());
        let r = entry(
            "4",
            "Rickards, T., & De Cock, C. (1999). Sociological Paradigms and Organizational Creativity. In R. E. Purser & A. Montuori (Eds.), Social Creativity (Vol. 2, pp. 235-256). Cresskill: Hampton Press, Inc.",
        );
        let book = work("Social Creativity", &["Montuori"], 2020);
        assert_eq!(judge(&r, pick(&r, std::slice::from_ref(&book)).unwrap()).0, State::Unsure);
    }
    #[test]
    fn dblp_writes_arxiv_numbers_its_own_way() {
        let r = references("References\n[1] D. Bahdanau, K. Cho, and Y. Bengio. Neural machine translation by jointly learning to align and translate. CoRR, abs/1409.0473, 2014.");
        assert_eq!(r[0].ids, [Id::Arxiv("1409.0473".into())]);
    }
    #[test]
    fn each_index_is_asked_only_for_what_it_could_have() {
        assert_eq!(indexes("Hebb, D. O. The Organization of Behaviour (Wiley, New York, 1949)."), ["crossref", "books", "openalex"]);
        assert_eq!(indexes("Eugenio Moggi. Notions of computation and monads. Information and Computation, 93(1):55–92, 1991."), ["crossref", "arxiv", "openalex"]);
        assert_eq!(indexes("Bohm, D. (2004). On Creativity. London: Routledge."), ["crossref", "arxiv", "books", "openalex"]);
    }
    #[test]
    fn a_publisher_is_no_title() {
        let r = entry(
            "17",
            "T. Haigh. David K. Hsiao Interview: June 12-13, 2009; Mountain View, California. In ACM Oral History Interviews, New York, NY, USA, 2012. Association for Computing Machinery.",
        );
        assert!(pick(&r, &[work("Association for Computing Machinery", &["Longe Olumide Babatope"], 2016)]).is_none());
        let r = entry("4", "Smith, R., & Lee, K. (2016). Deep residual learning for image recognition. CVPR.");
        assert!(pick(&r, &[work("Deep Residual Learning for Image Recognition", &["He"], 2016)]).is_some());
    }
    #[test]
    fn what_no_index_could_have() {
        let state = |s: &str| absent(&entry("", s)).0;
        assert_eq!(state("Barlow, H. in Sensory Communication (ed. Rosenblith, W.) 217–234 (MIT Press, 1961)."), State::Unsure);
        assert_eq!(state("Rescorla, R. A. & Wagner, A. R. in Classical Conditioning II (eds Black, A. H.) 64–99 (New York, 1972)."), State::Unsure);
        assert_eq!(state("Jawahar Lal Chirimar. Proof Theoretic Approach. PhD thesis, University of Pennsylvania, May 1995."), State::Unsure);
        assert_eq!(state("Marchetti, L., & Okafor, D. (2022). Adaptive retrieval gating in long-form generation. Transactions of the ACL, 10."), State::Missing);
    }
    #[test]
    fn names_with_small_words_and_notes_after_the_list() {
        let r = references(
            "Text.\n\nReferences\n\nBohm, D. (2004). On Creativity. London: Routledge.\nde Brabandere, L. (2005). The Forgotten Half of Change: Greater Creativity. Chicago: Dearborn. 2005.\nNotes to an invited talk at the Workshop on Creativity.\nGuillet de Monthoux, P. (2004). The Art Firm: Aesthetic Management. Stanford: Stanford Business Books.\nIser, W. (2006). How to Do Theory. Oxford: Blackwell.\n\nNotes\ni\n\n* A nationwide programme should be introduced in 2004 to engage enterprises.\n* Broadcasters should take the same approach, see Foster (2004).\n",
        );
        assert_eq!(r.len(), 4, "{r:#?}");
    }
}
