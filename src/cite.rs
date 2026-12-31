//! References in a text: finding them, and comparing each with the work it points to. Plain text
//! in, plain judgement out; nothing here touches the network.
use crate::text;
use regex::Regex;
use std::collections::{BTreeMap, VecDeque};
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
    r"(?i)^[#*\s]*(?:[A-Z]\.?\s+|\d+\.?\s+)?(?:(?:end|foot)?notes[*:\s]*|(?:appendix|appendices|supplementary|acknowledge?ments?|checklist|author contributions|about the authors?)\b[^.]{0,120})$"
);
re!(MARK, r"^\s*(?:\[(?P<a>\d{1,3}|[A-Za-z][\w+&’' .,-]{0,40}\d{2,4}[a-z]?)\]|\((?P<b>\d{1,3})\)|(?P<c>\d{1,3})\.|[-*•‣])(?:\s+(?P<rest>\S.*)|\s*)$");
re!(ENTRY, r"(?m)^\s*@(\w+)\s*[{(]\s*([^,\s]*)\s*,");
re!(DOI, r#"(?i)\b10\.\d{4,9}/[^\s"<>{}|\\^`]+"#);
// DBLP writes an arXiv paper as "CoRR, abs/1409.0473".
re!(ARXIV, r"(?i)(?:\barxiv(?:\.org/(?:abs|pdf|html)/|[:.\s]\s*)|\bCoRR,?\s*abs/)(\d{4}\.\d{4,5}|[a-z-]+(?:\.[a-z]{2})?/\d{7})");
re!(PMID, r"(?i)(?:\bpmid:?\s*|pubmed\.ncbi\.nlm\.nih\.gov/)(\d{4,9})");
re!(URL, r#"(?i)\bhttps?://[^\s"<>\]}|\\^`]+"#);
re!(BARE, r"(?:^|[\s(\[])((?:[a-z0-9-]+\.)+(?:com|org|net|edu|gov|io|ai|dev|de|uk|ca|fr|ch|nl|eu)/[^\s\])]*)[\s.,;)\]]*(?:[(\[]?(?i:accessed|retrieved|last|visited)\b.*)?$");
re!(YEAR, r"\b(1[6-9]\d\d|20\d\d)[a-z]?\b");
re!(QUOTE, r#"[“"]([^“”"]{25,400})[”"]"#);
re!(
    NEW,
    r"^\s*(?:(?:(?:de|du|da|di|del|della|dos|van|von|der|den|ter|ten|la|le|el|al)\s+){0,3}\p{Lu}[\p{L}’'-]+(?:\s(?:(?:de|du|da|di|van|von|der|den|la|le)\s+){0,3}\p{Lu}[\p{L}’'-]+)?,?\s+(?:\p{Lu}\.|\p{Lu}{1,3}[,:.]|\p{Lu}[\p{L}’'-]+|et al|and |& )|\p{Lu}\.\s?(?:\p{Lu}\.\s?)*\p{Lu}[\p{L}’'-]+)"
);

re!(BRITISH, r"([a-z]{2})is(ations?|e|ed|es|ing|ers?)\b");
re!(COLOUR, r"([a-z]{2})our(s|al|ed|ing)?\b");
const COUNTS: [&str; 9] = ["two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"];
re!(COUNT, r"\b(?:two|three|four|five|six|seven|eight|nine|ten) ");
re!(JOURNAL, r"(?i)\d\s?\(\d+(?:[-–/]\d+)?\)\s?[:,]|\b(?:journal|proceedings|proc\.|conference|trans\.|transactions|arxiv|workshop|symposium)");
re!(BLANK, r"(?i)\barxiv[:.\s]\s*\d{4}\.x{3,5}\b");
re!(GLUED, r"(\p{L}\p{Ll})\.(\p{Lu}\p{Ll})");
re!(NAMED, r"^(?:(?:(?:de|du|van|von|der|den|la|le|da|di|dos)\s)*\p{Lu}[\p{L}’'-]*(?:\s\p{Lu}[\p{L}’'-]+)*\s\p{Lu}{1,4}(?:,?\s(?:and\s|&\s)?)?)+(?:,?\s?et al\.?)?:\s+(.+)$");
re!(BARE_EDITION, r"(?i)^\d+(?:st|nd|rd|th) (?:edn?|edition)\b");
re!(EDITION, r"(?i)(?:,”? in .*|[,.] \d+(?:st|nd|rd|th) (?:edn?|edition)\b.*)$");
re!(PREPRINT, r"(?i)\b(?:arxiv|corr|preprint)\b");
// "Barlow, H. in Sensory Communication (ed. Rosenblith, W.) 217–234"
re!(CHAPTER, r"^(?:(?:(?:von|van|de|der|den|la|le)\s)*\p{Lu}[\p{L}’'-]+,?\s(?:\p{Lu}\.[\s-]?){1,4}(?:(?:,|&|and)\s+)?)+(?:et al\.\s+)?in \p{Lu}");
re!(
    GREY,
    r"(?i)\b(?:thesis|dissertation|lecture notes|(?:technical|tech\.?|research|internal|annual) rep(?:ort|\.)|report \d{4}|working paper|white paper|manuscript|unpublished|in preparation|personal communication|user(?:'s|’s)? (?:guide|manual)|press release)\b"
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
    let s = COLOUR.replace_all(&s, "${1}or$2");
    // "over two centuries" and "over 2 centuries"
    let s = COUNT.replace_all(&s, |c: &regex::Captures| COUNTS.iter().position(|w| *w == c[0].trim_end()).map_or(String::new(), |i| format!("{} ", i + 2))).replace(['‐', '‑'], "-");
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
        // "10.1101/2023.03.16.23286914(24" runs on into the text.
        let d = trim_id(m.as_str());
        let d = if d.matches('(').count() > d.matches(')').count() { &d[..d.rfind('(').unwrap_or(d.len())] } else { d };
        let d = d.trim_end_matches("/full").trim_end_matches("/abstract").trim_end_matches(".pdf").to_lowercase();
        match d.strip_prefix("10.48550/arxiv.") {
            Some(a) => add(Id::Arxiv(a.to_string())),
            // "10.1371/journal" is the first half of one that was cut in two.
            None if d.split_once('/').is_some_and(|x| x.1.contains(|c: char| c.is_ascii_digit())) => add(Id::Doi(d)),
            None => {}
        }
    }
    for c in ARXIV.captures_iter(s) {
        add(Id::Arxiv(c[1].to_lowercase()));
    }
    for c in PMID.captures_iter(s) {
        add(Id::Pmid(c[1].to_string()));
    }
    // Two addresses may stand together without a space. One in another's path or query is part of it.
    let apart = |u: &'_ str| u.char_indices().skip(9).map(|x| x.0).find(|i| (u[*i..].starts_with("http://") || u[*i..].starts_with("https://")) && !u[..*i].ends_with(['/', '=', ':', '?']));
    for u in URL.find_iter(s).map(|m| m.as_str()).flat_map(|u| apart(u).map_or(vec![u], |i| vec![&u[..i], &u[i..]])) {
        let u = trim_id(u);
        // A line break can cut an address short of a usable host.
        let host = u.split('/').nth(2).unwrap_or("");
        if ids_in_address(u) || !host.trim_end_matches('.').contains('.') {
            continue;
        }
        add(Id::Url(u.to_string()));
    }
    out
}
/// An address without "https://" at the end of an entry. Elsewhere it may be the journal's.
pub fn bare(said: &str) -> Option<String> {
    BARE.captures(said).map(|c| format!("https://{}", trim_id(&c[1]))).filter(|u| !ids_in_address(u))
}
fn ids_in_address(u: &str) -> bool {
    DOI.is_match(u) || ARXIV.is_match(u) || PMID.is_match(u)
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Letters whose marks a PDF gives as signs of their own, before or after them: "G¨odel", "O¨ ckinger".
fn marks(s: &str) -> String {
    let vowel = |c: char| "aeiouyAEIOUY".contains(c);
    let all: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while let Some(&c) = all.get(i) {
        i += 1;
        let Some(mark) = [('¨', '\u{308}'), ('´', '\u{301}'), ('ˆ', '\u{302}'), ('˜', '\u{303}'), ('ˇ', '\u{30c}')].iter().find(|m| m.0 == c).map(|m| m.1) else {
            out.push(c);
            continue;
        };
        let (last, next) = (out.chars().last().unwrap_or(' '), all.get(i).copied().unwrap_or(' '));
        if vowel(last) || (last.is_alphabetic() && (c == 'ˇ' || !vowel(next))) {
            out.push(mark);
            // The gap after a capital is the PDF's too.
            if last.is_uppercase() && next == ' ' && all.get(i + 1).is_some_and(|c| c.is_lowercase()) {
                i += 1;
            }
        } else if vowel(next) {
            out.extend([next, mark]);
            i += 1;
        } else {
            out.push(c);
        }
    }
    out
}

/// Lines put together. A hyphen at a line's end joins the halves of a word; an address broken there
/// is mended too.
fn mend(raw: &str) -> String {
    let mut said = String::new();
    for l in raw.lines().map(str::trim) {
        let word = said.rsplit(' ').next().unwrap_or("");
        let broken = word.contains("://") || word.to_lowercase().contains("doi") || word.starts_with("10.");
        if said.ends_with('-') && l.starts_with(|c: char| c.is_lowercase()) && !broken {
            said.pop();
        } else {
            // "…/01/31/chatg" and "pt-we-must-teach-students" are one address, "…/01/31" and "accessed 2 May" are not.
            let next = l.split(' ').next().unwrap_or("").trim_end_matches(['.', ',', ';']);
            let cut = broken
                && l.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                && (said.ends_with(['/', '-', '_'])
                    || (said.ends_with('.')
                        && (next.contains(['.', '/', '-']) || matches!(next, "html" | "htm" | "pdf" | "php") || (next.contains(|c: char| c.is_ascii_digit()) && !YEAR.is_match(next))))
                    || (word.contains("://") && next.contains(['-', '/', '_', '.'])));
            if !cut && !said.is_empty() {
                said.push(' ');
            }
        }
        said += l;
    }
    marks(&one_line(&said))
}

fn entry(label: &str, raw: &str) -> Ref {
    let said: String = mend(raw).chars().take(900).collect();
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
        let mut parts = vec![field("author").replace(" and others", " et al").replace(" and ", ", "), field("title"), place, field("year")];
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
    // Marks that only turn up further down are those of another list, in an appendix.
    let led = lines.iter().filter(|l| !l.trim().is_empty()).take(8).any(|l| MARK.is_match(l));
    let marks = if led { lines.iter().filter(|l| MARK.is_match(l)).count() } else { 0 };
    let numbers: Vec<(usize, u32)> = lines.iter().enumerate().filter_map(|(i, l)| Some((i, MARK.captures(l).as_ref().and_then(number)?))).collect();
    // A PDF may give a column's numbers first and its entries after them. "25. 26. 27." goes on.
    let goes_on = |i: usize| numbers.iter().position(|n| n.0 == i).is_some_and(|k| numbers.len() > k + 2 && (1..3).all(|j| numbers[k + j].1 == numbers[k].1 + j as u32));
    let mut ahead: VecDeque<String> = VecDeque::new();
    let mut out: Vec<(String, String)> = vec![];
    let mut empty_before = true;
    let mut last = None;
    for (i, l) in lines.into_iter().enumerate() {
        if l.trim().is_empty() {
            empty_before = true;
            continue;
        }
        let was = out.last().map(|e| e.1.as_str()).unwrap_or("");
        let new = NEW.is_match(l) && !l.starts_with("In ");
        // Page breaks and page numbers fall in the middle of entries. A number is also what is left
        // of an address that the line above cuts short.
        let cut = was.split_whitespace().next_back().is_some_and(|w| w.contains("10.") && w.ends_with(['/', '.', '-']));
        if l.starts_with("## Page ") || (!cut && l.chars().all(|c| c.is_ascii_digit() || c == '/' || c == ' ')) {
            continue;
        }
        let done = (YEAR.is_match(was) || !ids(was).is_empty()) && was.trim_end().ends_with(['.', ')', ']', '/']) | was.trim_end().ends_with(|c: char| c.is_ascii_digit());
        // Numbers rise by one. Any other number at the start of a line belongs to the entry itself.
        let mark = MARK.captures(l).filter(|c| match number(c) {
            Some(n) => last.is_none_or(|p| n > p && (n < p + 3 || goes_on(i))),
            None => true,
        });
        if let Some(n) = mark.as_ref().and_then(number) {
            last = Some(n);
        }
        match mark {
            Some(c) if marks > 1 => {
                let label = ["a", "b", "c"].iter().find_map(|k| c.name(k)).map_or("", |m| m.as_str());
                if let Some(e) = out.pop_if(|e| e.1.is_empty()) {
                    ahead.push_back(e.0);
                }
                let rest = c.name("rest").map_or("", |m| m.as_str());
                if !rest.is_empty() {
                    ahead.clear();
                }
                out.push((label.to_string(), rest.to_string()));
            }
            _ if !ahead.is_empty() && was.is_empty() => {
                if let (Some(e), Some(first)) = (out.last_mut(), ahead.pop_front()) {
                    ahead.push_back(std::mem::replace(&mut e.0, first));
                    e.1 = l.to_string();
                }
            }
            _ if !ahead.is_empty() && done && new => out.push((ahead.pop_front().unwrap_or_default(), l.to_string())),
            _ if marks > 1 => match out.last_mut() {
                Some(e) if e.1.len() < 900 => e.1 += &format!("\n{l}"),
                _ => {}
            },
            _ if out.is_empty() || (empty_before && (done || new)) || (done && new) => out.push((String::new(), l.trim().to_string())),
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

/// Markdown without its blocks of code: an address in a program is no source. A text that is mostly
/// one block, such as a list someone pasted, stays whole.
fn prose(s: &str) -> String {
    let mut code = false;
    let kept = s.split_inclusive('\n').filter(|l| {
        let fence = l.trim_start().starts_with("```");
        code ^= fence;
        !code && !fence
    });
    let kept: String = kept.collect();
    if kept.len() * 2 > s.len() { kept } else { s.to_string() }
}

/// The text without the lines that a paper repeats on every page, and its own address if they hold it.
fn pages(s: &str) -> (String, Vec<String>) {
    // Only the page number and the like may differ from page to page, never the address: a list may
    // give each DOI on a line of its own.
    let plain = |l: &str| format!("{:?} {}", ids(l), DOI.replace_all(l.trim(), "").chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect::<String>());
    let lines: Vec<&str> = s.lines().collect();
    // They stand alone, between empty lines.
    let empty = |i: usize| lines.get(i).is_none_or(|l| l.trim().is_empty());
    let alone = |i: usize| (i == 0 || empty(i - 1)) && empty(i + 1) && !MARK.is_match(lines[i]) && lines[i].chars().filter(|c| c.is_alphabetic()).count() > 9;
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (_, l) in lines.iter().enumerate().filter(|(i, l)| alone(*i) || DOI.is_match(l)) {
        *seen.entry(plain(l)).or_default() += 1;
    }
    let mut own = vec![];
    let kept = lines.iter().enumerate().filter(|(i, l)| {
        let again = (alone(*i) || DOI.is_match(l)) && seen.get(&plain(l)).is_some_and(|n| *n > 2);
        if again {
            own.extend(ids(l).into_iter().filter_map(|i| if let Id::Doi(d) = i { Some(d) } else { None }));
        }
        !again
    });
    let kept = kept.map(|l| *l.1).collect::<Vec<_>>().join("\n") + "\n";
    own.dedup();
    (kept, own)
}

/// Every reference in a text: the entries of its list, then the links and identifiers in its body.
pub fn references(s: &str) -> Vec<Ref> {
    let (s, own) = pages(&prose(&s.replace("\r\n", "\n")));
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
    for (place, p) in blocks.map(mend).enumerate() {
        let here: Vec<(Id, usize)> = ids(&p)
            .into_iter()
            .filter(|i| !matches!(i, Id::Doi(d) if own.iter().any(|o| d.strip_prefix(o.as_str()).is_some_and(|x| x.is_empty() || x.starts_with(['.', '/'])))))
            .map(|id| (at_in(&p, &id), id))
            .map(|(at, id)| (id, at))
            .collect();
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
    // "Lönnstedt I, Speed T: Replicated microarray data"
    let t = title_words(NAMED.captures(said).and_then(|c| c.get(1)).map_or(said, |m| m.as_str()));
    let t = EDITION.replace(&t, "").into_owned();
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
    let ordinary = |w: &str| w.len() > 3 && w.chars().all(|c| c.is_lowercase() || c == '-' || c == ',') && !matches!(w.trim_end_matches(','), "editors" | "eds" | "with" | "others");
    // Names come before a title, and they hold no ordinary word.
    let first = |at: usize, s: &str| !s[..at].split_whitespace().any(ordinary);
    if let Some(c) = QUOTE.captures(said).or_else(|| re_find(r"[“‘]([^“”]{15,300})[”’]", said)).filter(|c| first(c.get(0).map_or(0, |m| m.start()), said)) {
        return c[1].trim_end_matches([',', '.']).to_string();
    }
    let s = DOI.replace_all(said, " ").into_owned();
    let s = URL.replace_all(&s, " ").into_owned();
    // "and Andrew Y. Ng.Dynamic pooling" lacks a space.
    let s = GLUED.replace_all(&s, "$1. $2").into_owned();
    // "Surname, A. B. (2017). Title. Journal": what follows the year.
    if let Some(m) = Regex::new(r"\(\s*(?:1[6-9]|20)\d\d[a-z]?[^)]{0,20}\)[.,:]?\s+").expect("built-in pattern").find(&s).filter(|m| first(m.start(), &s)) {
        let t = s[m.end()..].split(". ").next().unwrap_or("").trim();
        if t.split_whitespace().count() > 1 {
            return t.trim_end_matches('.').to_string();
        }
    }
    // "A. Surname and B. Surname. Title. In Proceedings": the first sentence that holds an ordinary
    // word, since names have none.
    let parts =
        || s.split(". ").flat_map(|p| p.split("? ")).map(str::trim).filter(|p| p.split_whitespace().count() > 1 && !p.starts_with(['[', '(']) && !p.starts_with("In ") && !BARE_EDITION.is_match(p));
    if let Some(t) = parts().find(|p| p.split_whitespace().any(ordinary)) {
        return t.trim_end_matches(['.', ',']).to_string();
    }
    // Otherwise the sentence with the most plain words.
    let plain = |p: &str| p.split_whitespace().filter(|w| w.len() > 1 && w.starts_with(|c: char| c.is_lowercase())).count() * 2 + p.split_whitespace().count();
    let publisher = |p: &str| {
        let p = p.split(" (").next().unwrap_or("");
        YEAR.is_match(p) || ["Press", "University", "Springer", "Wiley", "Association for", "Society", "IEEE"].iter().any(|w| p.contains(w))
    };
    // "Molten Salt Reactors: An Overview. Frontiers in Energy Research": the journal comes second.
    let names = ["and", "et", "al", "de", "du", "del", "da", "di", "dos", "van", "von", "der", "den", "la", "le"];
    let small = |w: &str| w.starts_with(char::is_lowercase) && !names.contains(&w);
    if let Some(t) = parts().find(|p| p.split_whitespace().count() > 2 && !publisher(p) && (p.contains(':') || p.split_whitespace().any(small))) {
        return t.trim_end_matches('.').to_string();
    }
    parts().max_by_key(|p| (!publisher(p), plain(p.split(" (").next().unwrap_or("")))).unwrap_or("").to_string()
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
        let whole = head.split_whitespace().count() > 3 && squash(&said).contains(&squash(head));
        let short = if whole {
            1.0
        } else if t.len() >= 3 {
            text::coverage(&t, &said)
        } else {
            0.0
        };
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

/// How many authors the entry names, and those of them that the work does not have.
fn strangers(said: &str, w: &Work) -> (usize, Vec<String>) {
    // The names are what stands before the title.
    let start: String = squash(&level(&w.title)[1]).chars().take(16).collect();
    let Some(at) = said.char_indices().map(|x| x.0).filter(|i| !said[..*i].ends_with(char::is_alphanumeric)).find(|i| squash(&level(&said[*i..])[1]).starts_with(&start)) else { return (0, vec![]) };
    if w.authors.len() < 2 || start.len() < 4 {
        return (0, vec![]);
    }
    let at = said.find(&title_in(said)).filter(|i| *i > 0).map_or(at, |i| i.min(at));
    let initial = |t: &str| t.split(['.', '-']).all(|p| p.chars().count() < 3 && p.chars().all(char::is_uppercase));
    // An ordinary word means that this is no list of names.
    if said[..at].split(|c: char| !c.is_alphanumeric()).any(|t| t.len() > 3 && t.chars().all(char::is_lowercase) && !matches!(t, "others" | "editors" | "with")) {
        return (0, vec![]);
    }
    let mut names = vec![];
    let mut alone = 0;
    let head = said[..at].replace(" and ", ",").replace(['&', ';'], ",");
    for part in head.split(',') {
        let all: Vec<&str> = part
            .split_whitespace()
            .filter(|t| {
                t.chars().any(char::is_alphabetic)
                    && !t.contains(['?', '\u{fffd}'])
                    && !matches!(t.trim_matches(['.', '(', ')']), "et" | "al" | "Jr" | "Sr" | "II" | "III" | "eds" | "ed" | "editors" | "others")
            })
            .collect();
        let long: Vec<&str> = all.iter().copied().filter(|t| !initial(t)).collect();
        if all.is_empty() {
        } else if long.is_empty() {
            alone += 1;
        } else {
            names.push((long, all.len()));
        }
    }
    // "Agrawal, L. A., Tan, S." has initials on their own; "Hao Jiang, Bo Pang" has whole names.
    // "Agrawal, Lakshya, Tan, Shangyin" looks like four people, so it is not judged.
    if alone * 3 < names.len() && names.first().is_none_or(|n| n.1 < 2) {
        return (0, vec![]);
    }
    let real = level(&w.authors.join(" ")).join(" ");
    let (words, run) = (real.split(|c: char| !c.is_alphanumeric()).filter(|x| x.len() > 1).collect::<Vec<_>>(), squash(&real));
    let known = |n: &[&str]| {
        n.iter().flat_map(|t| level(t)).any(|t| t.split(|c: char| !c.is_alphanumeric()).any(|t| t.len() > 1 && (words.contains(&t) || (t.len() > 4 && words.iter().any(|w| text::near(w, t))))))
            || run.contains(&squash(&level(&n.join(" "))[1]))
    };
    (names.len(), names.iter().filter(|n| n.0.iter().any(|t| t.starts_with(char::is_uppercase)) && !known(&n.0)).map(|n| n.0.last().unwrap_or(&"").trim_matches(['.', '(', ')']).to_string()).collect())
}

/// Whether two DOIs are one, when a PDF has dropped a hyphen or put more behind it.
pub fn same_doi(given: &str, link: &str) -> bool {
    let (a, b) = (squash(given), squash(link.trim_start_matches("https://doi.org/")));
    b.len() > 8 && (a.starts_with(&b) || (a.len() > 12 && b.starts_with(&a)))
}

/// Whether an identifier led to a work other than the one the text describes.
pub fn other(r: &Ref, w: &Work) -> bool {
    r.full && title_match(&r.said, &w.title) < 0.45
}

/// Compare what a text says about a work with the work itself.
pub fn judge(r: &Ref, w: &Work) -> (State, String) {
    if let Some((kind, date, doi)) = w.notices.iter().find(|n| matches!(n.0.as_str(), "retraction" | "withdrawal" | "removal")) {
        let what = if kind == "retraction" { "retracted" } else { "withdrawn" };
        return (State::Retracted, if doi.is_empty() { format!("The index marks it as {what}.") } else { format!("{}{} {date}, see https://doi.org/{doi}", what[..1].to_uppercase(), &what[1..]) });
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
    } else if back(&r.said, &w.title) < 0.8 && level(&w.title).iter().all(|x| text::coverage(&text::terms(x), &level(&r.said).join(" ")) < 0.7) {
        // Each has words that the other lacks: the same beginning, and then something else.
        notes.push("The title goes on differently in the index.".into());
    }
    if !by && !w.authors.is_empty() {
        state = State::Differs;
        notes.push(format!("The authors are {}.", names(&w.authors)));
    }
    if w.authors.is_empty() {
        notes.push("The index names no authors to compare.".into());
    }
    let years: Vec<i32> = YEAR.captures_iter(&URL.replace_all(&DOI.replace_all(&r.said, " "), " ")).filter_map(|c| c[1].parse().ok()).collect();
    let dated = w.year.filter(|y| !years.is_empty() && years.iter().all(|s| (s - y).abs() > 1));
    let (named, lacking) = strangers(&r.said, w);
    if by && !lacking.is_empty() {
        // One name may be a slip in the index. Half of them are not, nor is one with another year.
        if (lacking.len() > 1 || dated.is_some()) && lacking.len() * 2 >= named {
            state = State::Differs;
        }
        let real = w.authors.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
        notes.push(format!("Not among its authors: {}. The index has {real}{}.", lacking.join(", "), if w.authors.len() > 6 { " and others" } else { "" }));
    }
    if BLANK.is_match(&r.said) {
        state = State::Differs;
        notes.push("Its arXiv number is not filled in.".into());
    }
    if let Some(y) = dated {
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

/// A title to look up, and its first words, in case the entry or the index has the rest differently.
pub fn starts(title: &str) -> Vec<String> {
    let words: Vec<&str> = title.split_whitespace().collect();
    let mut out = vec![title.to_string()];
    if words.len() > 7 {
        out.push(words[..6].join(" ").trim_end_matches(|c: char| !c.is_alphanumeric()).to_string());
    }
    out
}

/// The work an entry without an identifier most likely means, if any of these is it.
pub fn pick<'a>(r: &Ref, found: &'a [Work]) -> Option<&'a Work> {
    let score = |w: &Work| {
        let t = title_match(&r.said, &w.title);
        let short = text::terms(&w.title).len() < 3;
        let by = author_named(&r.said, w);
        let year = w.year.is_some_and(|y| r.said.contains(&y.to_string()));
        // Online in one year and in print the next is common.
        let beside = w.year.is_some_and(|y| [y - 1, y + 1].iter().any(|y| r.said.contains(&y.to_string())));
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
        let enough = if year || w.year.is_none() || !YEAR.is_match(&r.said) { by || back >= 0.6 } else { same || back >= if beside { 0.75 } else { 0.85 } };
        if !enough {
            return if holder(&r.said, &w.title) { 0.1 } else { 0.0 };
        }
        let whole = squash(&level(&title_in(&r.said))[1]) == squash(&level(&w.title)[1]);
        t + back + if by { 1.0 } else { 0.0 } + if year { 0.3 } else { 0.0 } + if whole { 0.2 } else { 0.0 }
    };
    found.iter().map(|w| (score(w), w)).filter(|x| x.0 > 0.0).max_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1)
}
/// The indexes that could have an entry without an identifier, in the order to ask them. "titles" is
/// OpenAlex's list, which is quick and free of charge; "openalex" is its search, of which there are a
/// hundred a day.
pub fn indexes(said: &str) -> Vec<&'static str> {
    let mut out = vec!["titles", "crossref"];
    out.extend((!JOURNAL.is_match(said)).then_some("books"));
    out.extend(PREPRINT.is_match(said).then_some("arxiv"));
    out.push("openalex");
    out
}

/// What to say of an entry that none of the indexes has.
pub fn absent(r: &Ref) -> (State, &'static str) {
    if CHAPTER.is_match(&r.said) {
        (State::Unsure, "The entry gives no title for the chapter, so there is nothing to look up.")
    } else if GREY.is_match(&r.said) {
        (State::Unsure, "Not in the indexes, which hold few theses, reports and notes. Look for the work itself.")
    } else if BLANK.is_match(&r.said) {
        (State::Missing, "Its arXiv number is not filled in, and no index has a work with this title and these authors.")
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
        let r = references("@article{x,\n  author = {M. L. Goniewicz and J. Knysak and others},\n  title = {Levels of selected carcinogens and toxicants in vapour},\n  year = {2014},\n}\n");
        assert_eq!(title_in(&r[0].said), "Levels of selected carcinogens and toxicants in vapour");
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
    fn a_title_changed_at_its_end_is_noted() {
        let r = references(
            "References\n[1] T. Priebe and S. Markus. Business information modeling: A methodology for data-intensive strategic thinking in games. In 2015 IEEE International Conference on Big Data, 2015.",
        );
        let w = work("Business information modeling: A methodology for data-intensive projects, data science and big data governance", &["Priebe", "Markus"], 2015);
        assert_eq!(judge(&r[0], &w), (State::Found, "The title goes on differently in the index.".into()));
        let w = work("Business information modeling: A methodology for data-intensive strategic thinking in games", &["Priebe", "Markus"], 2015);
        assert_eq!(judge(&r[0], &w), (State::Found, String::new()));
    }
    #[test]
    fn a_paper_with_its_own_address_on_every_page() {
        let foot = "PLOS ONE | https://doi.org/10.1371/journal.pone.0185809 October 18, 2017\n\n18 / 21\n\n";
        let s = format!(
            "Citation: Hallmann CA (2017) More than 75 percent. https://doi.org/10.1371/journal.\npone.0185809\n\n{foot}Fig 1. Traps. https://doi.org/10.1371/journal.pone.0185809.g001\n\n{foot}References\n1.\n\nO¨ ckinger E, Smith HG. Semi-natural grasslands as population sources for insects. J Appl Ecol. 2007; 44(1):50–59.\n\n{foot}2.\n\nBrown VK. Insect herbivores and plant succession. Oikos. 1985; 44:17–22. https://doi.org/10.2307/\n3544037\n"
        );
        let r = references(&s);
        assert_eq!(r.len(), 2, "{r:#?}");
        assert!(r[0].said.starts_with("O\u{308}ckinger E, Smith") && r[0].ids.is_empty(), "{r:#?}");
        assert_eq!(title_in(&r[0].said), "Semi-natural grasslands as population sources for insects");
        assert_eq!(r[1].ids, [Id::Doi("10.2307/3544037".into())]);
        let each = |n: usize| format!("[{n}] Ann Lee. 2019. A study of the number {n} in lists. In Proc. KDD.\n\nhttps://doi.org/10.1145/3292500.333070{n}\n\n");
        let r = references(&format!("References\n{}", (1..7).map(each).collect::<String>()));
        assert!(r.len() == 6 && r.iter().all(|r| r.ids.len() == 1), "{r:#?}");
        assert_eq!([marks("G¨odel, Mu¨ller, Rad´o, Sˇida´k"), marks("Jose´ de")], ["Go\u{308}del, Mu\u{308}ller, Rado\u{301}, S\u{30c}ida\u{301}k".to_string(), "Jose\u{301} de".into()]);
    }
    #[test]
    fn a_list_without_marks_before_an_appendix_with_bullets() {
        let one = |n: usize| {
            format!(
                "Jason Yosinski, Jeff Clune, and Hod Lipson. 2014. How transferable are features in {}. In Advances in Neural Information Processing Systems.\n\n",
                "networks of many layers ".repeat(n + 1).trim()
            )
        };
        let s = format!("Body.\n\nReferences\n{}Appendix\n• 80% of the time: replace the word.\n• 10% of the time: keep it, as in 2015 and before that too.\n", (0..9).map(one).collect::<String>());
        assert_eq!(references(&s).len(), 9);
        let broken = references(
            "References\n[1] Rigolino, R. With ChatGPT, we are all editors now. Inside Higher Ed. https://www.insidehighered.com/2023/01/31/chatg\npt-we-must-teach-students (2023).\n[2] A second one, of 2023, so that there are two in the list.\n",
        );
        assert_eq!(broken[0].ids, [Id::Url("https://www.insidehighered.com/2023/01/31/chatgpt-we-must-teach-students".into())]);
    }
    #[test]
    fn a_column_of_numbers_before_its_entries() {
        let s = "References\n1. Lönnstedt I, Speed T: Replicated microarray data. Stat Sinica 2002,\n12:31–46.\n2. Wu H, Wang C, Wu Z: A new shrinkage estimator for dispersion. Biostatistics 2013, 14:232–243.\n\n25.\n26.\n\n27.\n\nHardcastle T, Kelly K: baySeq: empirical Bayesian methods for\nidentifying differential expression. Bioinformatics 2010, 11:422.\nVan De Wiel MA, Leday GGR: Bayesian analysis of data by\nestimating priors. Biostatistics 2013, 14:113–128.\nBoer JM, Huber WK, Sültmann H:\nIdentification of genes in cells. Genome Res 2001, 11:1861–1870.\n\n28. Anders S, Reyes A, Huber W: Detecting differential usage of exons. Genome Res 2012, 22:2008–2017.\n";
        let r = references(s);
        assert_eq!(r.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["1", "2", "25", "26", "27", "28"], "{r:#?}");
        assert_eq!(title_in(&r[0].said), "Replicated microarray data");
        assert!(r[4].said.starts_with("Boer JM") && r[2].said.ends_with("11:422."), "{r:#?}");
    }
    #[test]
    fn code_is_no_source_and_the_whole_title_wins() {
        let text = "Read the [guide](https://a.org/guide) first, it explains what the settings mean.\n\n```toml\nurl = \"https://b.org/api/{name}\"\n```\n";
        assert_eq!(references(text).into_iter().flat_map(|r| r.ids).collect::<Vec<_>>(), [Id::Url("https://a.org/guide".into())]);
        assert_eq!(references("```\nLee 2020, https://b.org/paper\n```\n").len(), 1);
        let work = |title: &str| Work { title: title.into(), authors: vec!["Ann Lee".into()], ..Default::default() };
        let near = [work("Deep Residual Learning for Image Recognition"), work("Deep Residual Learning for Image Recognition: A Survey")];
        assert_eq!(pick(&entry("4", "Smith, R., & Lee, K. (2016). Deep residual learning for image recognition. CVPR."), &near).map(|w| w.title.len()), Some(44));
    }
    #[test]
    fn what_a_pdf_glues_together() {
        assert_eq!(ids("Digit. Health https://doi.org/10.1101/2023.03.16.23286914(24Mar 2023)"), [Id::Doi("10.1101/2023.03.16.23286914".into())]);
        assert_eq!(ids("https://github.com/a/b_chttp://nlp.seas.harvard.edu/x.html"), [Id::Url("https://github.com/a/b_c".into()), Id::Url("http://nlp.seas.harvard.edu/x.html".into())]);
        assert_eq!(bare("S. Chintala. convnet-benchmarks, 2016. github.com/soumith/convnet-benchmarks."), Some("https://github.com/soumith/convnet-benchmarks".into()));
        assert_eq!(bare("Bernard, C. Lectures (Thomas, Springfield, 1974). www.nature.com/reviews/neuro © 2010 Macmillan"), None);
        assert_eq!(absent(&entry("16", "von Helmholtz, H. in Treatise on Physiological Optics Vol. III 3rd edn (Voss, Hamburg, 1909).")).0, State::Unsure);
        assert_eq!(bare("arXiv preprint, 1412.7755, 2014. arxiv.org/abs/1412.7755."), None);
        assert_eq!([mend("see https://tensorflow.org.\nand"), mend("https://a.org/x.\nhtml")], ["see https://tensorflow.org. and", "https://a.org/x.html"]);
        assert_eq!(ids("https://web.archive.org/web/2020/http://a.com/b").len(), 1);
        assert_eq!(title_match("Habel JC. Butterfly community shifts over 2 centuries. Conservation Biology. 2015", "Butterfly community shifts over two centuries"), 1.0);
        let of = |s: &str| title_in(s);
        assert_eq!(of("B. Goodwin, M. A. Fraige, D. W. Muir. Molten Salt Reactors: An Overview. Frontiers in Energy Research. 2020"), "Molten Salt Reactors: An Overview");
        assert_eq!(
            of("R.E. Keeton. The Significance of Atiyah's Accidents, Compensation and the Law. Cambridge Law Journal. 1972"),
            "The Significance of Atiyah's Accidents, Compensation and the Law"
        );
        assert_eq!(of("Tabachnick, B. G., and Fidell, L. S. (2001). Using Multivariate Statistics, 4th Edn. Boston: Allyn and Bacon."), "Using Multivariate Statistics");
        assert_eq!(
            of("Abramowitz M, Stegun I: Handbook of Mathematical Functions. 1st edition. New York, USA: Dover Publications; 1965. [Dover Books on mathematics]"),
            "Handbook of Mathematical Functions"
        );
        assert_eq!(
            of("Cohen, J. (1965). Some statistical issues in psychological research,” in Handbook of Clinical Psychology, ed B. B. Wolman (New York, NY: McGraw-Hill), 95–121."),
            "Some statistical issues in psychological research"
        );
        assert_eq!(
            title_match(
                "Schmidt, F. L. (1992). What do data really mean. Am. Psychol. 47, 1173–1181.",
                "What do data really mean? Research findings, meta-analysis, and cumulative knowledge in psychology"
            ),
            1.0
        );
    }
    #[test]
    fn a_title_among_notes_and_addresses() {
        for (said, title) in [
            (
                "Rao, R. P. & Ballard, D. H. Predictive coding in the visual cortex: a functional interpretation. Nature Neurosci. 2, 79–87 (1998). Applies predictive coding to cortical processing.",
                "Predictive coding in the visual cortex: a functional interpretation",
            ),
            (
                "von der Malsburg, C. The Correlation Theory of Brain Function. Internal Report 81–82, Dept. Neurobiology, Max-Planck-Institute for Biophysical Chemistry (1981).",
                "The Correlation Theory of Brain Function",
            ),
            (
                "Min Zhang, and Jingbo Zhu. Fast and accurate shift-reduce constituent parsing. In Proceedings of the ACL, 2013. 12 Figure 3: the verb ‘making’, completing the phrase ‘making...more difficult’.",
                "Fast and accurate shift-reduce constituent parsing",
            ),
            ("Kim, Y. “Structured Attention Networks,” in Proc. ICLR, 2017.", "Structured Attention Networks"),
            ("Christopher D. Manning, and Andrew Y. Ng.Dynamic pooling and unfolding recursive autoencoders. In Advances, 2011", "Dynamic pooling and unfolding recursive autoencoders"),
            ("Culler, J. (1997). A Very Short Introduction to Literary Theory. Oxford: Oxford University Press.", "A Very Short Introduction to Literary Theory"),
        ] {
            assert_eq!(title_in(said), title);
        }
    }
    #[test]
    fn invented_co_authors() {
        let see = |said: &str, authors: &[&str]| {
            let r = Ref { said: said.into(), full: true, ..Default::default() };
            let (s, why) = judge(&r, &work(&title_in(said), authors, 2020));
            (s, why)
        };
        let (s, why) = see(
            "Andrey Malinin, David Uthoff, Roman Heil, Yaya Li, and Mark Gales. Ensemble distribution distillation. International Conference on Learning Representations (ICLR), 2020",
            &["Andrey Malinin", "Bruno Mlodozeniec", "Mark Gales"],
        );
        assert_eq!((s, why.as_str()), (State::Differs, "Not among its authors: Uthoff, Heil, Li. The index has Andrey Malinin, Bruno Mlodozeniec, Mark Gales."));
        for (said, authors) in [
            ("Agrawal, L. A., Tan, S., & Khattab, O. (2020). Reflective prompt evolution can outperform learning. Nature.", &["Agrawal", "Tan", "Khattab"][..]),
            ("Yao, Shunyu, Zhao, Jeffrey, and Yu, Dian. Synergizing reasoning and acting in language models. In ICLR, 2020.", &["Yao", "Zhao", "Yu"]),
            (
                "Oriol Vinyals & Kaiser, Koo, Petrov, Sutskever, and Hinton. Grammar as a foreign language. In Advances, 2020.",
                &["Oriol Vinyals", "Lukasz Kaiser", "Terry Koo", "Slav Petrov", "Ilya Sutskever", "Geoffrey Hinton"],
            ),
            ("A. van den Oord, J.-Y. Girard, et al. A generative model for raw audio signals. arXiv, 2020.", &["Aaron van den Oord", "Jean-Yves Girard", "Heiga Zen"]),
        ] {
            assert_eq!(see(said, authors), (State::Found, String::new()), "{said}");
        }
        let (said, authors) = ("Watkins, C. J. C. H. & Dayan, P. Q-learning. Mach. Learn. 8, 279–292 (2020).", &["Watkins", "Dayan"]);
        assert_eq!(judge(&Ref { said: said.into(), full: true, ..Default::default() }, &work("Q-learning", authors, 2020)), (State::Found, String::new()));
        assert_eq!(see("Sheng Shi and et al. Maskgpt: Uniform denoising diffusion for language. arXiv preprint arXiv:2401.XXXX, 2020", &["Sheng Shi"]).0, State::Differs);
    }
    #[test]
    fn dblp_writes_arxiv_numbers_its_own_way() {
        let r = references("References\n[1] D. Bahdanau, K. Cho, and Y. Bengio. Neural machine translation by jointly learning to align and translate. CoRR, abs/1409.0473, 2014.");
        assert_eq!(r[0].ids, [Id::Arxiv("1409.0473".into())]);
    }
    #[test]
    fn each_index_is_asked_only_for_what_it_could_have() {
        assert_eq!(indexes("Hebb, D. O. The Organization of Behaviour (Wiley, New York, 1949)."), ["titles", "crossref", "books", "openalex"]);
        assert_eq!(indexes("Eugenio Moggi. Notions of computation and monads. Information and Computation, 93(1):55–92, 1991."), ["titles", "crossref", "openalex"]);
        assert_eq!(indexes("Bohm, D. (2004). On Creativity. London: Routledge."), ["titles", "crossref", "books", "openalex"]);
        assert_eq!(indexes("Kim, Y. Structured attention networks. arXiv preprint, 2017."), ["titles", "crossref", "arxiv", "openalex"]);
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
