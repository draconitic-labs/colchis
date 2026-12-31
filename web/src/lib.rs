//! The reference checks of Colchis for a page in a browser. The page asks the indexes; this finds
//! the references in a text and judges what came back, with the same code as the command.
#[path = "../../src/cite.rs"]
#[allow(dead_code)]
mod cite;
#[path = "../../src/text.rs"]
#[allow(dead_code)]
mod text;
#[path = "../../src/word.rs"]
mod word;

use cite::{Id, Ref, State, Work};
use serde_json::{Value, json};
use std::cell::RefCell;

thread_local!(static REFS: RefCell<Vec<Ref>> = const { RefCell::new(vec![]) });

#[unsafe(no_mangle)]
pub extern "C" fn give(len: usize) -> *mut u8 {
    Box::leak(vec![0u8; len].into_boxed_slice()).as_mut_ptr()
}
/// Take back what `give` or an answer handed out.
///
/// # Safety
/// `at` and `len` must be exactly what was handed out, and used only once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn take(at: *mut u8, len: usize) {
    drop(unsafe { input(at, len) });
}
unsafe fn input(at: *mut u8, len: usize) -> Vec<u8> {
    unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(at, len)) }.into_vec()
}
/// Address and length in one number.
fn output(s: String) -> u64 {
    let b = Box::leak(s.into_bytes().into_boxed_slice());
    (b.as_mut_ptr() as u64) << 32 | b.len() as u64
}

/// The references in a text, as a JSON list.
///
/// # Safety
/// The input comes from `give` and is taken back here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn references(at: *mut u8, len: usize) -> u64 {
    let said = String::from_utf8_lossy(&unsafe { input(at, len) }).into_owned();
    let all = cite::references(&said);
    let id = |i: &Id| match i {
        Id::Doi(s) => json!(["doi", s]),
        Id::Arxiv(s) => json!(["arxiv", s]),
        Id::Pmid(s) => json!(["pmid", s]),
        Id::Url(s) => json!(["url", s]),
    };
    let out: Vec<Value> = all.iter().map(|r| json!({"label": r.label, "said": r.said, "full": r.full, "ids": r.ids.iter().map(id).collect::<Vec<_>>(), "title": cite::title_in(&r.said), "starts": cite::starts(&cite::title_in(&r.said)), "page": cite::bare(&r.said), "book": cite::book_in(&r.said), "indexes": cite::indexes(&r.said), "absent": [cite::absent(r).0.word(), cite::absent(r).1]})).collect();
    REFS.set(all);
    output(json!(out).to_string())
}

/// What reference `i` is, given works from an index: the one its identifier names (`known`), or
/// several that a search returned. JSON null when none of them is it.
///
/// # Safety
/// The input comes from `give` and is taken back here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn settle(i: usize, known: bool, at: *mut u8, len: usize) -> u64 {
    let v: Value = serde_json::from_slice(&unsafe { input(at, len) }).unwrap_or_default();
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let works: Vec<Work> = v
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| Work {
            title: s(&w["title"]),
            authors: w["authors"].as_array().into_iter().flatten().map(s).collect(),
            year: w["year"].as_i64().map(|y| y as i32),
            venue: String::new(),
            link: s(&w["link"]),
            notices: w["notices"].as_array().into_iter().flatten().map(|n| (s(&n[0]), s(&n[1]), s(&n[2]))).collect(),
        })
        .collect();
    let answer = REFS.with_borrow(|all| {
        let r = all.get(i)?;
        let w = if known { works.first() } else { cite::pick(r, &works) }?;
        let (state, why) = cite::judge(r, w);
        Some(json!({"state": state.word(), "sure": matches!(state, State::Found | State::Retracted), "other": known && cite::other(r, w), "why": why, "title": w.title, "by": cite::names(&w.authors), "year": w.year, "link": w.link}))
    });
    output(answer.unwrap_or_default().to_string())
}

/// The text of a file: a PDF, a Word document or plain text. Empty if there is none.
///
/// # Safety
/// The input comes from `give` and is taken back here.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn file(at: *mut u8, len: usize) -> u64 {
    let b = unsafe { input(at, len) };
    output(if b.starts_with(b"%PDF") {
        pdf_extract::extract_text_from_mem_by_pages(&b).unwrap_or_default().iter().map(|p| text::even(p)).collect::<Vec<_>>().join("\n\n")
    } else if b.starts_with(b"PK\x03\x04") {
        word::text(&b).unwrap_or_default()
    } else {
        String::from_utf8_lossy(&b).into_owned()
    })
}
