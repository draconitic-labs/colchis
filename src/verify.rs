//! Checks the sources a text names: whether each exists, is the work the text says it is, was
//! retracted, and holds the words quoted from it.
use crate::cite::{self, Id, Ref, State, Work};
use crate::library::Record;
use crate::net::Refusal;
use crate::read::ReadOpts;
use crate::store::Page;
use crate::{App, html, outside, text, word};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
pub struct Checked {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub state: &'static str,
    /// The reference as the text has it.
    pub said: String,
    /// What it turned out to be.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub link: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// Quoted words that are not on the page they are credited to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quotes_missing: Vec<String>,
    pub quotes_found: usize,
    #[serde(skip)]
    pub rank: State,
    /// Quotations of its paragraph that its page holds, and those it does not.
    #[serde(skip)]
    held: Vec<String>,
    #[serde(skip)]
    absent: Vec<(String, bool)>,
    #[serde(skip)]
    place: usize,
}

fn work(r: &Record) -> Work {
    let list = |k: &str| -> Vec<String> {
        match r.fields.get(k) {
            Some(serde_json::Value::Array(a)) => a.iter().filter_map(|v| v.as_str()).map(str::to_string).collect(),
            Some(serde_json::Value::String(s)) => vec![s.clone()],
            _ => vec![],
        }
    };
    let (dois, dates) = (list("notice_dois"), list("notice_dates"));
    let mut notices: Vec<_> =
        list("notices").into_iter().enumerate().map(|(i, k)| (k, dates.get(i).map(|d| d.chars().take(10).collect()).unwrap_or_default(), dois.get(i).cloned().unwrap_or_default())).collect();
    if r.fields.get("retracted").is_some_and(|v| v == true) {
        notices.push(("retraction".into(), String::new(), String::new()));
    }
    if list("comment").iter().any(|c| c.to_lowercase().contains("withdrawn")) {
        notices.push(("withdrawal".into(), String::new(), String::new()));
    }
    Work {
        title: html_free(&r.title),
        authors: list("authors"),
        year: r.date.as_ref().and_then(|d| d.get(..4)?.parse().ok()),
        venue: list("venue").pop().unwrap_or_default(),
        link: r.url.replace("https://doi.org/10.48550/arxiv.", "https://arxiv.org/abs/").replace("https://doi.org/10.48550/arXiv.", "https://arxiv.org/abs/"),
        notices,
    }
}
fn html_free(s: &str) -> String {
    crate::library::strip_html(s).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An arXiv number without its version.
fn bare(a: &str) -> &str {
    a.rsplit_once('v').filter(|(n, v)| !n.is_empty() && !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())).map_or(a, |x| x.0)
}

/// arXiv's own records by number.
type Preprints = BTreeMap<String, Work>;

impl App {
    /// arXiv allows one request every three seconds but answers for many papers at once.
    fn preprints(&self, refs: &[Ref], end: Instant) -> Preprints {
        let mut ids: Vec<&str> = refs.iter().flat_map(|r| &r.ids).filter_map(|i| if let Id::Arxiv(a) = i { Some(bare(a)) } else { None }).collect();
        ids.sort_unstable();
        ids.dedup();
        let mut out = Preprints::new();
        for some in ids.chunks(100) {
            let Ok(found) = self.records("arxiv.paper", "number", &some.join(","), some.len(), end) else { continue };
            out.extend(found.into_iter().filter(|w| !w.title.is_empty()).filter_map(|w| Some((bare(w.link.split_once("/abs/")?.1).to_string(), w))));
        }
        out
    }

    fn records(&self, op: &str, key: &str, value: &str, limit: usize, end: Instant) -> Result<Vec<Work>, Refusal> {
        let (p, o) = self.library.op(op).ok_or_else(|| Refusal::Local(format!("{op} is not in this library")))?;
        let given = BTreeMap::from([(key.to_string(), value.to_string())]);
        loop {
            match self.library.call(&self.net, p, o, &given, limit, end) {
                // A long list meets every service's limit, so wait when it asks for a minute or less.
                Err(Refusal::Limited(_, s)) if s <= 60 && Instant::now() + Duration::from_secs(s as u64 + 1) < end => std::thread::sleep(Duration::from_secs(s.max(1) as u64)),
                r => return r.map(|a| a.records.iter().map(work).collect()),
            }
        }
    }

    /// The work behind an identifier.
    fn by_id(&self, id: &Id, known: &Preprints, end: Instant) -> Result<Work, Refusal> {
        let first = |r: Result<Vec<Work>, Refusal>, what: String| r.and_then(|v| v.into_iter().find(|w| !w.title.is_empty()).ok_or(Refusal::Missing(404, what)));
        match id {
            Id::Doi(d) => match self.records("crossref.work", "doi", d, 1, end) {
                Err(Refusal::Missing(..)) => first(self.records("datacite.doi", "doi", d, 1, end), format!("doi.org/{d}")),
                r => first(r, format!("doi.org/{d}")),
            },
            Id::Arxiv(a) if known.contains_key(bare(a)) => Ok(known[bare(a)].clone()),
            Id::Arxiv(a) => {
                // Not in arXiv's answer, or arXiv is busy: every paper it has is also a DOI at DataCite, a day or so later.
                let d = format!("10.48550/arXiv.{}", bare(a));
                first(self.records("datacite.doi", "doi", &d, 1, end), String::new()).or_else(|_| first(self.records("arxiv.paper", "number", a, 1, end), format!("arxiv.org/abs/{a}")))
            }
            Id::Pmid(p) => first(self.records("pubmed.article", "id", p, 1, end), format!("pubmed.ncbi.nlm.nih.gov/{p}")),
            Id::Url(u) => Err(Refusal::BadUrl(u.clone())),
        }
    }

    /// The work that OpenAlex's list of titles has for this entry.
    fn titles(&self, r: &Ref, title: &str, end: Instant) -> Result<Vec<Work>, Refusal> {
        for q in cite::starts(title) {
            let mut near = self.records("openalex.title", "q", &q, 10, end)?;
            for w in &mut near {
                w.authors = w.authors.iter().flat_map(|a| a.split(", ")).filter(|a| *a != "et al." && a.contains(char::is_alphabetic)).map(str::to_string).collect();
            }
            if let Some(id) = cite::pick(r, &near).and_then(|w| w.link.rsplit('/').next()) {
                let mut found = self.records("openalex.work", "work", id, 1, end)?;
                // Crossref also knows of later corrections and retractions.
                if let Some(w) = found.first_mut()
                    && let Some(d) = w.link.strip_prefix("https://doi.org/").filter(|d| !d.starts_with("10.48550/"))
                    && let Ok(more) = self.records("crossref.work", "doi", d, 1, end)
                {
                    w.notices.splice(0..0, more.into_iter().flat_map(|m| m.notices));
                }
                return Ok(found);
            }
        }
        Ok(vec![])
    }

    /// The work an entry means when it gives no identifier.
    fn by_words(&self, r: &Ref, end: Instant) -> Result<Option<Work>, Refusal> {
        let q: String = r.said.split_whitespace().filter(|w| !w.contains("://") && !w.contains("10.")).collect::<Vec<_>>().join(" ").chars().take(300).collect();
        let (title, book) = (cite::title_in(&r.said), cite::book_in(&r.said));
        let mut near: Option<(State, Work)> = None;
        let mut trouble = None;
        for name in cite::indexes(&r.said) {
            let (op, q) = match name {
                "crossref" => ("crossref.match", &q),
                "arxiv" => ("arxiv.title", &title),
                "books" => ("openlibrary.books", &book),
                "titles" => ("", &title),
                _ => ("openalex.works", &title),
            };
            if q.split_whitespace().count() < 2 {
                continue;
            }
            match if op.is_empty() { self.titles(r, q, end) } else { self.records(op, "q", q, 6, end) } {
                Ok(found) => {
                    if let Some(w) = cite::pick(r, &found) {
                        // OpenAlex's list holds stray records too, so with a doubt about one of them the
                        // others are asked as well.
                        let (s, why) = cite::judge(r, w);
                        if s == State::Retracted || (s == State::Found && (why.is_empty() || name != "titles")) {
                            return Ok(Some(w.clone()));
                        }
                        if near.as_ref().is_none_or(|n| s == State::Found && n.0 != s) {
                            near = Some((s, w.clone()));
                        }
                    }
                }
                Err(e) => {
                    trouble.get_or_insert(e);
                }
            }
        }
        match (near, trouble) {
            (None, Some(e)) => Err(e),
            (n, _) => Ok(n.map(|n| n.1)),
        }
    }

    fn verify_one(&self, r: &Ref, known: &Preprints, end: Instant) -> Checked {
        let mut c = Checked {
            label: r.label.clone(),
            state: "",
            said: r.said.clone(),
            title: String::new(),
            authors: vec![],
            year: None,
            link: String::new(),
            why: String::new(),
            quotes_missing: vec![],
            quotes_found: 0,
            rank: State::Unsure,
            held: vec![],
            absent: vec![],
            place: r.place,
        };
        let settle = |c: &mut Checked, w: &Work, (rank, why): (State, String), before: &str| {
            (c.title, c.authors, c.year, c.link) = (w.title.clone(), w.authors.clone(), w.year, w.link.clone());
            (c.rank, c.why) = (rank, format!("{before} {why}").trim().to_string());
        };
        let mut ids = r.ids.clone();
        ids.sort_by_key(|i| matches!(i, Id::Url(_)));
        let mut wrong = String::new();
        let mut done = false;
        for id in ids.iter().take(3) {
            if let Id::Url(u) = id {
                // An entry that names a paper is judged by the paper, not by the page about it.
                if wrong.is_empty() || !r.full {
                    self.page_check(r, u, &mut c, end);
                    done = true;
                    // The page may be gone, or closed to Colchis, while the work itself is there.
                    if r.full
                        && matches!(c.rank, State::Missing | State::Unsure)
                        && let Ok(Some(w)) = self.by_words(r, end)
                        && let (s, why) = cite::judge(r, &w)
                        && s != State::Differs
                    {
                        let gone = if c.rank == State::Missing { std::mem::take(&mut c.why) } else { String::new() };
                        settle(&mut c, &w, (s, why), &gone);
                    }
                }
                break;
            }
            match self.by_id(id, known, end) {
                Ok(w) => {
                    settle(&mut c, &w, cite::judge(r, &w), "");
                    // A wrong number under a real work: say which one was meant.
                    if cite::other(r, &w)
                        && let Ok(Some(meant)) = self.by_words(r, end)
                        && let (s, why) = cite::judge(r, &meant)
                        && s != State::Differs
                    {
                        settle(&mut c, &meant, (s.min(State::Differs), why), &format!("Its identifier belongs to another work, \"{}\".", w.title));
                    }
                    if let (false, Id::Arxiv(a)) = (r.quotes.is_empty(), id) {
                        let o = ReadOpts { deadline: end, ..ReadOpts::new(40) };
                        if let Ok(p) = self.read(&format!("https://arxiv.org/pdf/{a}"), &o) {
                            quotes(r, &p, &mut c);
                        }
                    }
                    done = true;
                    break;
                }
                Err(Refusal::Missing(..)) => {
                    wrong = match id {
                        Id::Doi(d) => format!("The DOI {d} does not exist."),
                        Id::Arxiv(a) => format!("There is no arXiv paper {a}."),
                        Id::Pmid(p) => format!("There is no PubMed record {p}."),
                        Id::Url(_) => String::new(),
                    };
                    c.rank = State::Missing;
                    c.why.clone_from(&wrong);
                }
                Err(e) => {
                    c.why = e.to_string();
                    done = true;
                    break;
                }
            }
        }
        if !done && r.full {
            let none = cite::absent(r);
            match if none.0 == State::Unsure && none.1.contains("no title") { Ok(None) } else { self.by_words(r, end) } {
                Ok(Some(w)) => {
                    let (s, why) = cite::judge(r, &w);
                    if r.ids.iter().any(|i| matches!(i, Id::Doi(d) if cite::same_doi(d, &w.link))) {
                        wrong.clear();
                    }
                    // The work is real; its identifier is not.
                    let s = if wrong.is_empty() { s } else { s.min(State::Differs) };
                    settle(&mut c, &w, (s, why), &wrong);
                }
                Ok(None) => {
                    c.rank = if wrong.is_empty() { none.0 } else { State::Missing };
                    c.why = format!("{wrong} {}", none.1).trim().to_string();
                }
                Err(e) if wrong.is_empty() => {
                    (c.rank, c.why) = match &e {
                        // The list of titles did answer.
                        Refusal::Limited(h, s) if h == "the search of api.openalex.org" => {
                            (none.0, format!("{} OpenAlex's search for other wordings is used up for {}.", none.1, crate::net::span(*s)))
                        }
                        _ => (State::Unsure, format!("The other indexes don't have it, and {e}")),
                    };
                }
                Err(_) => {}
            }
        }
        // "github.com/soumith/convnet-benchmarks": no index has it, but its page is there.
        if r.full
            && ids.is_empty()
            && matches!(c.rank, State::Missing | State::Unsure)
            && let Some(u) = cite::bare(&r.said)
        {
            let mut page = c.clone();
            page.why.clear();
            self.page_check(r, &u, &mut page, end);
            if page.rank == State::Found {
                c = page;
            }
        }
        c.state = c.rank.word();
        c
    }

    fn page_check(&self, r: &Ref, u: &str, c: &mut Checked, end: Instant) {
        let o = ReadOpts { deadline: end.min(Instant::now() + Duration::from_secs(40)), render: true, ..ReadOpts::new(40) };
        c.link = u.to_string();
        match self.read(u, &o) {
            Ok(p) => {
                c.rank = State::Found;
                c.title.clone_from(&p.title);
                quotes(r, &p, c);
            }
            Err(Refusal::Missing(code, _)) => {
                c.rank = State::Missing;
                c.why = format!("The page is gone (HTTP {code}).");
                if let Some((p, o)) = self.library.op("wayback.snapshot") {
                    let end = end.min(Instant::now() + Duration::from_secs(12));
                    let saved = self.library.call(&self.net, p, o, &BTreeMap::from([("url".to_string(), u.to_string())]), 1, end);
                    if let Some(s) = saved.ok().and_then(|a| a.records.into_iter().next()).filter(|s| !s.url.is_empty()) {
                        c.why += &format!(" Saved copy: {}", s.url.replacen("http://", "https://", 1));
                    }
                }
            }
            Err(e) => c.why = e.to_string(),
        }
    }

    /// Check every source, worst first. What is not reached before `end` is reported as such.
    pub fn verify(self: &Arc<Self>, refs: Vec<Ref>, end: Instant) -> Vec<Checked> {
        let known = self.preprints(&refs, end);
        let next = AtomicUsize::new(0);
        let out = Mutex::new(vec![]);
        std::thread::scope(|s| {
            for _ in 0..6.min(refs.len()) {
                let _ = std::thread::Builder::new().stack_size(4 << 20).spawn_scoped(s, || {
                    while let Some((i, r)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, refs.get(i)?))) {
                        let mut c = self.verify_one(r, &known, end);
                        if Instant::now() >= end && c.rank == State::Unsure {
                            c.why = "Not reached in time. Run it again: the answers so far are kept.".into();
                        }
                        out.lock().unwrap_or_else(|e| e.into_inner()).push((i, c));
                    }
                });
            }
        });
        let mut out = out.into_inner().unwrap_or_else(|e| e.into_inner());
        out.sort_by_key(|x| x.0);
        let mut all: Vec<Checked> = out.into_iter().map(|x| x.1).collect();
        settle_quotes(&mut all);
        all.sort_by_key(|c| c.rank);
        all
    }
}

fn quotes(r: &Ref, p: &Page, c: &mut Checked) {
    if r.quotes.is_empty() {
        return;
    }
    let body = cite::squash(&text::plain(&format!("{} {}", p.title, p.text)));
    for (q, near) in &r.quotes {
        if cite::holds(&body, q) { c.held.push(q.clone()) } else { c.absent.push((q.clone(), *near)) }
    }
}

/// Decide about quotations once every page of a paragraph is read: one is missing when none of the
/// paragraph's sources holds it, and that is said once, at the source nearest to it.
fn settle_quotes(all: &mut [Checked]) {
    let seen: Vec<(usize, State, Vec<String>, usize)> = all.iter().map(|c| (c.place, c.rank, c.held.clone(), c.absent.len())).collect();
    for c in all.iter_mut() {
        let beside = || seen.iter().filter(|s| s.0 == c.place);
        c.quotes_found = c.held.len();
        // A source that could not be read may be the one that holds it.
        if beside().any(|s| s.1 == State::Unsure) {
            continue;
        }
        c.quotes_missing = c.absent.iter().filter(|(q, near)| *near && !beside().any(|s| s.2.contains(q))).map(|a| a.0.clone()).collect();
        if !c.quotes_missing.is_empty() {
            c.rank = c.rank.min(State::Differs);
            c.state = c.rank.word();
            c.why = format!("{} The page does not hold the quoted words.", c.why).trim().to_string();
        }
    }
}

/// The text of a file: a PDF, a Word document, a web page, or anything written as plain text.
pub fn file_text(path: &str) -> Result<String, String> {
    let bytes = if path == "-" {
        let mut b = vec![];
        std::io::Read::read_to_end(&mut std::io::stdin().lock(), &mut b).map(|_| b)
    } else {
        std::fs::read(path)
    }
    .map_err(|e| format!("{path}: {e}"))?;
    if bytes.starts_with(b"%PDF") {
        return outside::pdf(bytes, Duration::from_secs(60));
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return word::text(&bytes).ok_or(format!("{path}: only Word documents (.docx) can be read from this kind of file"));
    }
    let t = String::from_utf8_lossy(&bytes).into_owned();
    if t.trim_start().get(..9).is_some_and(|h| h.eq_ignore_ascii_case("<!doctype") || h.to_lowercase().starts_with("<html")) {
        let at = url::Url::parse("https://localhost/").map_err(|e| e.to_string())?;
        return Ok(html::extract(&t, &at, false).page.text);
    }
    Ok(t)
}

/// The result as text: a count, then each source, trouble first.
pub fn report(all: &[Checked]) -> (String, String) {
    let count = |s: State| all.iter().filter(|c| c.rank == s).count();
    let parts: Vec<String> = [State::Found, State::Differs, State::Missing, State::Retracted, State::Unsure]
        .into_iter()
        .filter(|s| count(*s) > 0)
        .map(|s| format!("{} {}", count(s), if s == State::Differs && count(s) > 1 { "differ" } else { s.word() }))
        .collect();
    let q: usize = all.iter().map(|c| c.quotes_found).sum();
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let head = format!("{} source{}: {}.{}", all.len(), s(all.len()), parts.join(", "), if q > 0 { format!(" {q} quotation{} confirmed.", s(q)) } else { String::new() });
    let mut body = String::new();
    for c in all {
        let label = if c.label.is_empty() { String::new() } else { format!("[{}] ", c.label) };
        let cut = |s: &str, n: usize| if s.chars().count() > n { format!("{}…", s.chars().take(n).collect::<String>().trim_end()) } else { s.to_string() };
        body += &format!("{}: {label}{}\n", c.state.to_uppercase(), cut(&c.said, if c.rank == State::Found { 110 } else { 260 }));
        for q in &c.quotes_missing {
            body += &format!("  not there: \"{}\"\n", cut(q, 160));
        }
        if !c.why.is_empty() {
            body += &format!("  {}\n", c.why);
        }
        if !c.title.is_empty() {
            let by = cite::names(&c.authors);
            let year = c.year.map(|y| y.to_string()).unwrap_or_default();
            let who = [by, year].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
            body += &format!("  is: {}{} {}\n", cut(&c.title, 200), if who.is_empty() { String::new() } else { format!(" ({who})") }, c.link);
        } else if !c.link.is_empty() {
            body += &format!("  {}\n", c.link);
        }
    }
    (head, body)
}
