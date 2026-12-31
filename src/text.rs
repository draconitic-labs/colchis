//! Words, passages and scoring. Everything here is plain arithmetic on text, with no model.
use std::collections::{HashMap, HashSet};

const STOP: &str = " a about above after again against all also am an and any are as at be because been before being below between both but by came can could currently did do does doing down during each else ever few for from further gave get gets give gives given go goes got had has have having he her here hers him his how i if in into is it its itself just know last let like long make many may me mean means might more most much must my need new no nor not now of off on once one only or other our out over own please put recent right said same say see shall she should show so some someone still such take tell than that the their them then there these they this those through to today too under until up upon us use used uses using very want was way we were what whats when where which while who whom whose why will with within without would yet you your explain describe find list ";

/// Words that shape a question without naming its subject. Fine in a page search, harmful in an
/// API that wants every word to match.
const FRAME: &str = " paper papers article articles introduced introduce proposed propose original originally describing described describes reported report name named called difference value values accept accepts official officially number many long identifier id version latest newest release released current currently first launch answer source question publish published ";

pub fn is_frame(w: &str) -> bool {
    FRAME.contains(&format!(" {w} "))
}

pub fn is_stop(w: &str) -> bool {
    STOP.contains(&format!(" {w} "))
}

/// Split into lowercase words, keeping version numbers and identifiers whole ("5.6.1", "c++").
pub fn words(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut w = String::new();
    let mut push = |w: &mut String| {
        let t = w.trim_matches(|c: char| matches!(c, '.' | '-' | '\'' | '_'));
        if !t.is_empty() {
            out.push(t.to_string());
        }
        w.clear();
    };
    for c in s.chars() {
        // Typeset pages write 2027–28 and people ask for 2027-28.
        let c = if matches!(c, '\u{2010}'..='\u{2013}' | '\u{2212}') {
            '-'
        } else if c == '’' {
            '\''
        } else {
            c
        };
        if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | '#') || (c == '\'' && !w.is_empty()) {
            w.extend(c.to_lowercase());
        } else if c == ',' && w.ends_with(|c: char| c.is_ascii_digit()) {
            w.push(','); // 1,000 stays one number; a trailing comma is trimmed below
        } else {
            if w.ends_with(',') {
                w.pop();
            }
            push(&mut w);
        }
        if w.ends_with(',') && c != ',' && !c.is_ascii_digit() {
            w.clear();
        }
    }
    if w.ends_with(',') {
        w.pop();
    }
    push(&mut w);
    out
}

/// A light English stemmer: enough to join "attributes" to "attribute" and "resolved" to "resolve".
pub fn stem(w: &str) -> String {
    if w.len() < 4 || !w.bytes().all(|b| b.is_ascii_alphabetic() || b == b'\'') {
        return w.to_string();
    }
    let w = w.strip_suffix("'s").unwrap_or(w);
    let mut s = w;
    for (suffix, keep) in [("ations", 4), ("ation", 4), ("ings", 4), ("ing", 4), ("ied", 3), ("ies", 3), ("ers", 4), ("er", 4), ("ed", 4), ("es", 4), ("s", 3), ("ly", 4), ("e", 4)] {
        if let Some(r) = w.strip_suffix(suffix)
            && r.len() >= keep
            && !(suffix == "s" && r.ends_with(['s', 'u', 'i']))
        {
            // "Setting" is "set" with a doubled letter.
            s = if matches!(suffix, "ing" | "ings" | "ed") { ["tt", "nn", "pp", "gg", "mm"].iter().find(|d| r.ends_with(*d)).map_or(r, |_| &r[..r.len() - 1]) } else { r };
            break;
        }
    }
    // One spelling for British and American forms, and one word for a measure and its verb.
    let s = match s {
        "licenc" | "licence" => "licens",
        "weigh" | "heavy" => "weight",
        "tall" | "high" => "height",
        "long" => "length",
        "far" => "distanc",
        "deep" => "depth",
        "wide" => "width",
        "northern" | "southern" | "eastern" | "western" => &s[..s.len() - 3],
        _ => s.strip_suffix("ical").filter(|r| r.len() >= 4).map_or(s, |r| &s[..r.len() + 2]),
    };
    let s = s.strip_suffix('e').filter(|r| r.len() >= 4).unwrap_or(s);
    s.to_string()
}

/// Content words of a question, stemmed, in order, without repeats. Hyphenated and dotted words
/// also count as their parts, so "free-threaded" matches "free threaded".
pub fn terms(s: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    for w in words(s) {
        if is_stop(&w) {
            continue;
        }
        let t = stem(&w);
        if seen.insert(t.clone()) {
            out.push(t);
        }
        // The parts of an identifier too: json.dumps, work_mem. Not of a version: 3.14.
        let name = w.starts_with(|c: char| c.is_alphabetic());
        if w.contains(['-', '_']) || (name && w.contains('.')) {
            for p in w.split(['-', '_', '.']).filter(|p| (p.len() > 2 || (name && w.contains('.') && p.len() == 2)) && !is_stop(p)) {
                let t = stem(p);
                if seen.insert(t.clone()) {
                    out.push(t);
                }
            }
        }
    }
    out
}

fn bag(s: &str) -> Vec<String> {
    let mut v = vec![];
    let mut before = String::new();
    for w in words(s) {
        // "Designed by" and "manufacturer" both answer a question about the maker.
        if (w == "by" && matches!(before.as_str(), "made" | "designed" | "developed" | "created" | "built" | "manufactured" | "produced"))
            || matches!(w.as_str(), "manufacturer" | "manufacturers" | "maker" | "manufactures")
        {
            v.push("maker".into());
        }
        before.clone_from(&w);
        v.push(stem(&w));
        if w.contains(['-', '_', '.', '/']) {
            v.extend(w.split(['-', '_', '.', '/']).filter(|p| p.len() > 1).map(stem));
        }
    }
    v
}

/// BM25 of each text for the query terms, with rarity judged inside this group of texts.
pub fn bm25(query: &[String], texts: &[String]) -> Vec<f32> {
    let bags: Vec<Vec<String>> = texts.iter().map(|t| bag(t)).collect();
    let n = bags.len() as f32;
    let avg = (bags.iter().map(|b| b.len()).sum::<usize>() as f32 / n.max(1.0)).max(1.0);
    let mut df: HashMap<&str, f32> = HashMap::new();
    let tfs: Vec<HashMap<&str, f32>> = bags
        .iter()
        .map(|b| {
            let mut m = HashMap::new();
            for w in b {
                if let Some(q) = query.iter().find(|q| *q == w) {
                    *m.entry(q.as_str()).or_insert(0.0) += 1.0;
                }
            }
            for k in m.keys() {
                *df.entry(k).or_insert(0.0) += 1.0;
            }
            m
        })
        .collect();
    tfs.iter()
        .zip(&bags)
        .map(|(m, b)| {
            let norm = 1.2 * (0.4 + 0.6 * b.len() as f32 / avg);
            m.iter()
                .map(|(w, tf)| {
                    let d = df[w];
                    ((n - d + 0.5) / (d + 0.5) + 1.0).ln().max(0.15) * tf * 2.2 / (tf + norm)
                })
                .sum()
        })
        .collect()
}

/// Share of the query's terms that appear in `text`, weighted by how specific each looks.
pub fn coverage(query: &[String], text: &str) -> f32 {
    let b: HashSet<String> = bag(text).into_iter().collect();
    let (mut hit, mut all) = (0.0, 0.0);
    for q in query {
        let w = weight(q);
        all += w;
        if b.contains(q) {
            hit += w;
        }
    }
    if all == 0.0 { 0.0 } else { hit / all }
}
/// Like `coverage` for each of a group of texts, but a word counts by how rare it is among them.
pub fn rare_coverage(query: &[String], texts: &[String]) -> Vec<f32> {
    let bags: Vec<HashSet<String>> = texts.iter().map(|t| bag(t).into_iter().collect()).collect();
    let rare: Vec<f32> = query.iter().map(|q| bags.iter().filter(|b| b.contains(q)).count()).map(|d| if d == 0 { 0.0 } else { (bags.len() as f32 / d as f32).ln_1p() }).collect();
    let all = rare.iter().sum::<f32>().max(0.01);
    bags.iter().map(|b| query.iter().zip(&rare).filter(|(q, _)| b.contains(*q)).map(|(_, r)| r).sum::<f32>() / all).collect()
}
/// Digits and long words say more than short plain ones.
pub fn weight(term: &str) -> f32 {
    let digits = term.bytes().filter(u8::is_ascii_digit).count();
    // A year is in many texts; a version or model number is in few.
    if digits == 4 && term.len() == 4 && term.starts_with(['1', '2']) {
        1.0
    } else if digits > 0 || term.trim_matches(['.', '_']).contains(['.', '_']) {
        // So is an identifier: work_mem, json.dumps.
        2.0
    } else {
        (term.chars().count() as f32 / 6.0).clamp(0.6, 1.6)
    }
}

/// One slip away: a letter missing, added, changed or swapped.
pub fn near(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (ra, rb) = (&a[same..], &b[same..]);
    let skip = |r: &[char], n: usize| r.get(n..).unwrap_or_default().to_vec();
    skip(ra, 1) == rb || ra == skip(rb, 1) || skip(ra, 1) == skip(rb, 1) || (ra.len() > 1 && rb.len() > 1 && ra[0] == rb[1] && ra[1] == rb[0] && ra[2..] == rb[2..])
}

#[derive(Debug, Clone, PartialEq)]
pub struct Passage {
    pub heading: String,
    pub text: String,
    pub score: f32,
    /// Position of the passage in the page, as a character offset.
    pub at: usize,
}

/// Cut markdown into passages of roughly `size` characters that keep their heading.
pub fn split(md: &str, size: usize) -> Vec<Passage> {
    let mut out: Vec<Passage> = vec![];
    let mut trail: Vec<(usize, String)> = vec![];
    let (mut buf, mut start, mut at) = (String::new(), 0, 0);
    let mut fence = false;
    let heading = |t: &[(usize, String)]| t.iter().rev().take(2).rev().map(|x| x.1.as_str()).collect::<Vec<_>>().join(" > ");
    let mut flush = |buf: &mut String, start: usize, trail: &[(usize, String)]| {
        if buf.trim().chars().count() > 1 {
            out.push(Passage { heading: heading(trail), text: buf.trim().to_string(), score: 0.0, at: start });
        }
        buf.clear();
    };
    for line in md.split_inclusive('\n') {
        if line.starts_with("```") {
            fence = !fence;
        }
        let level = line.bytes().take_while(|b| *b == b'#').count();
        if !fence && (1..=6).contains(&level) && line.as_bytes().get(level) == Some(&b' ') {
            flush(&mut buf, start, &trail);
            trail.retain(|(l, _)| *l < level);
            trail.push((level, line[level..].trim().chars().take(100).collect()));
            start = at + line.len();
        } else {
            let gap = line.trim().is_empty();
            if (buf.len() > size && (gap || fence || line.starts_with(['|', '-']))) || buf.len() > size * 2 {
                flush(&mut buf, start, &trail);
                start = at;
            }
            // One enormous line (a minified table, a long paragraph) is cut at sentence ends.
            if line.len() > size * 2 {
                for piece in sentences(line) {
                    if buf.len() + piece.len() > size && !buf.is_empty() {
                        flush(&mut buf, start, &trail);
                    }
                    if buf.is_empty() {
                        start = at;
                    }
                    buf.push_str(piece);
                    at += piece.len();
                }
                continue;
            }
            buf.push_str(line);
        }
        at += line.len();
    }
    flush(&mut buf, start, &trail);
    out
}

fn sentences(s: &str) -> Vec<&str> {
    let mut out = vec![];
    let (mut from, mut prev) = (0, ' ');
    for (i, c) in s.char_indices() {
        if (c == ' ' && matches!(prev, '.' | '!' | '?' | ';') && i - from > 40) || (c.is_whitespace() && i - from > 600) || i - from > 1200 {
            out.push(&s[from..i]);
            from = i;
        }
        prev = c;
    }
    out.push(&s[from..]);
    out
}

/// "At least 500" answers a question about a minimum.
fn spell_limits(mut s: String) -> String {
    for (said, meant) in [("at least", " minimum"), ("no less than", " minimum"), ("at most", " maximum"), ("up to", " maximum"), ("no more than", " maximum")] {
        if s.contains(said) {
            s.push_str(meant);
        }
    }
    s
}

/// The best passages of one page for a question, best first.
///
/// `figure` says the question asks for a number, so passages that hold one come first.
pub fn best(md: &str, title: &str, query: &[String], figure: bool, keep: usize) -> Vec<Passage> {
    let mut all = split(md, 700);
    all.truncate(4000);
    let texts: Vec<String> = all.iter().map(|p| spell_limits(plain(&format!("{} {} {}", p.heading, p.heading, p.text)))).collect();
    let scores = bm25(query, &texts);
    let in_title = terms(title);
    // Words already in the page title say little about which passage answers the question.
    let rest: Vec<String> = query.iter().filter(|q| !in_title.contains(q)).cloned().collect();
    for (i, p) in all.iter_mut().enumerate() {
        let cover = coverage(query, &texts[i]);
        let extra = if rest.is_empty() { cover } else { coverage(&rest, &texts[i]) };
        // Breadcrumbs and menus repeat the words of a question without saying anything.
        let substance = (texts[i].len() as f32 / 160.0).clamp(0.2, 1.0).sqrt();
        let figures = if figure && has_figure(&p.text) { 1.4 } else { 1.0 };
        p.score = scores[i] * (0.4 + cover + extra) * substance * figures + if i == 0 { 0.3 } else { 0.0 };
    }
    let mut order: Vec<usize> = (0..all.len()).filter(|i| all[*i].score > 0.0).collect();
    order.sort_by(|a, b| all[*b].score.total_cmp(&all[*a].score));
    order.truncate(keep);
    order.into_iter().map(|i| all[i].clone()).collect()
}

/// Does the question want a quantity, a date or a price?
pub fn wants_figure(question: &str) -> bool {
    let q = format!(" {} ", question.to_lowercase());
    [
        " how many ",
        " how much ",
        " how long ",
        " how far ",
        " how tall ",
        " how high ",
        " how deep ",
        " how heavy ",
        " weigh ",
        " how old ",
        " how fast ",
        " how large ",
        " how big ",
        " when ",
        " what year ",
        " size ",
        " price ",
        " cost ",
        " rate ",
        " ratio ",
        " population ",
        " percentage ",
        " percent ",
        " number of ",
        " limit ",
        " minimum ",
        " maximum ",
        " dose ",
        " value ",
        " default ",
        " version ",
        " total ",
        " deadline ",
        " date ",
    ]
    .iter()
    .any(|w| q.replace('?', " ").contains(w))
}
/// A number that measures something: not the number of a list item, section or standard.
pub fn has_figure(text: &str) -> bool {
    text.lines().any(|l| {
        let mut before = "";
        l.split_whitespace().enumerate().any(|(i, w)| {
            let core = w.trim_start_matches(['$', '€', '£', '(', '~', '*', '`', '<', '>', '=']);
            let label = matches!(before.to_ascii_lowercase().trim_end_matches('.'), "section" | "chapter" | "figure" | "table" | "http" | "rfc" | "step" | "page" | "appendix");
            before = w;
            core.starts_with(|c: char| c.is_ascii_digit()) && !label && (i != 0 || !core.ends_with('.')) && (i != 1 || !l.starts_with('#'))
        })
    })
}

/// Trim a passage to `max` characters around the densest run of query words.
pub fn focus(text: &str, query: &[String], figure: bool, max: usize) -> String {
    let n = text.chars().count();
    if n <= max {
        return text.to_string();
    }
    let lines: Vec<&str> = text.split_inclusive('\n').flat_map(|l| l.split_inclusive(". ")).collect();
    let hits: Vec<f32> = lines
        .iter()
        .map(|l| {
            let c = coverage(query, l);
            if figure && c > 0.0 && has_figure(l) { c + 0.3 } else { c }
        })
        .collect();
    let lens: Vec<usize> = lines.iter().map(|l| l.chars().count()).collect();
    let (mut best, mut span) = (-1.0, (0, 0));
    for i in 0..lines.len() {
        let (mut len, mut sum, mut j) = (0, 0.0, i);
        while j < lines.len() && len + lens[j] <= max {
            len += lens[j];
            sum += hits[j];
            j += 1;
        }
        if sum > best + 1e-4 && j > i {
            (best, span) = (sum, (i, j));
        }
    }
    if span.1 == 0 {
        return text.chars().take(max).collect::<String>() + "…";
    }
    let mut s = lines[span.0..span.1].concat().trim().to_string();
    if span.0 > 0 {
        s.insert(0, '…');
    }
    if span.1 < lines.len() {
        s.push('…');
    }
    s
}

/// Rough token count for English and code. Good to about 15 percent, used only for budgets.
pub fn tokens(s: &str) -> usize {
    s.chars().count().div_ceil(4)
}

/// Markdown reduced to prose for output: link targets and emphasis marks removed.
pub fn plain(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(i) = rest.find("](") {
        let (before, after) = rest.split_at(i);
        match (before.rfind('['), after[2..].find([')', '\n'])) {
            (Some(o), Some(end)) if after[2 + end..].starts_with(')') => {
                out.push_str(before[..o].strip_suffix('!').unwrap_or(&before[..o]));
                out.push_str(&before[o + 1..]);
                rest = &after[2 + end + 1..];
            }
            _ => {
                out.push_str(before);
                out.push_str("](");
                rest = &after[2..];
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "")
}

/// One page without trailing blanks. Where an empty line follows almost every line, as in text set
/// with wide spacing, those empty lines say nothing and are dropped.
pub fn even(page: &str) -> String {
    let lines: Vec<&str> = page.trim().lines().map(str::trim_end).collect();
    let pairs = lines.windows(2).filter(|w| !w[0].is_empty()).count();
    let spaced = lines.windows(2).filter(|w| !w[0].is_empty() && w[1].is_empty()).count();
    let wide = pairs > 6 && spaced * 10 > pairs * 8;
    let mut out: Vec<&str> = vec![];
    let mut empty = 0;
    for l in lines {
        if l.is_empty() {
            empty += 1;
            continue;
        }
        if empty > usize::from(wide) {
            out.push("");
        }
        empty = 0;
        out.push(l);
    }
    // Letters that a typeface draws as one are still two.
    [("ﬀ", "ff"), ("ﬁ", "fi"), ("ﬂ", "fl"), ("ﬃ", "ffi"), ("ﬄ", "ffl")].iter().fold(out.join("\n"), |s, (one, two)| s.replace(one, two))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn letters_drawn_as_one() {
        assert_eq!(even("Dataﬂow, efﬁcient\nand oﬃcial"), "Dataflow, efficient\nand official");
    }
    #[test]
    fn dashes_and_quotes_are_one_kind() {
        assert_eq!(words("The 2027–28 form isn’t open"), words("The 2027-28 form isn't open"));
    }
    #[test]
    fn words_keep_versions_and_numbers() {
        assert_eq!(words("xz 5.6.1, C++ and 1,000 pages. It's"), ["xz", "5.6.1", "c++", "and", "1,000", "pages", "it's"]);
        assert_eq!(words("a,b 12, x"), ["a", "b", "12", "x"]);
    }
    #[test]
    fn stems_join() {
        assert_eq!(["environment", "variables", "option", "configuration"].map(stem), ["environment", "variabl", "option", "configur"]);
        for (a, b) in [
            ("attributes", "attribute"),
            ("resolved", "resolve"),
            ("resolver", "resolve"),
            ("crawls", "crawl"),
            ("licences", "licence"),
            ("licensing", "licence"),
            ("weighs", "weight"),
            ("geological", "geologic"),
            ("northern", "north"),
            ("setting", "set"),
            ("planned", "plan"),
        ] {
            assert_eq!(stem(a), stem(b), "{a} {b}");
        }
        assert_eq!(terms("What does the free-threaded build do?"), ["free-threaded", "free", "thread", "build"]);
    }
    #[test]
    fn passages_find_the_answer() {
        let md = "# Limits\nIntro text here.\n\n## Quotas\nWith no API key: 1,000 requests per day.\n\n## Other\nNothing about it.\n";
        let b = best(md, "Limits", &terms("requests per day without an API key"), true, 2);
        assert_eq!(b[0].heading, "Limits > Quotas");
        assert!(md[b[0].at..].starts_with("With no API key"));
    }
    #[test]
    fn long_lines_are_cut() {
        let p = split(&"Many words are here. ".repeat(500), 700);
        assert!(p.len() > 5 && p.iter().all(|p| p.text.len() < 1500));
    }
    #[test]
    fn plain_drops_targets() {
        assert_eq!(plain("a [b](http://c) **d** ![i](x) e](f"), "a b d i e](f");
    }
}
