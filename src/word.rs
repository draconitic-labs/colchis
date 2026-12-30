//! Word documents.

/// The paragraphs of a .docx file, which is a zip archive with its text in word/document.xml.
pub fn text(zip: &[u8]) -> Option<String> {
    let n = |at: usize, len: usize| -> Option<usize> { zip.get(at..at + len).map(|b| b.iter().rev().fold(0, |a, x| a << 8 | *x as usize)) };
    // The directory at the end names every file and says where it starts.
    let end = zip.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let mut at = n(end + 16, 4)?;
    let mut text = String::new();
    for _ in 0..n(end + 10, 2)? {
        let (size, name, extra, note, start) = (n(at + 20, 4)?, n(at + 28, 2)?, n(at + 30, 2)?, n(at + 32, 2)?, n(at + 42, 4)?);
        let file = zip.get(at + 46..at + 46 + name)?;
        if [&b"word/document.xml"[..], b"word/footnotes.xml", b"word/endnotes.xml"].contains(&file) {
            let body = start + 30 + n(start + 26, 2)? + n(start + 28, 2)?;
            let raw = zip.get(body..body + size)?;
            let mut xml = String::new();
            match n(at + 10, 2)? {
                0 => xml = String::from_utf8_lossy(raw).into_owned(),
                _ => _ = std::io::Read::read_to_string(&mut std::io::Read::take(flate2::read::DeflateDecoder::new(raw), 60_000_000), &mut xml).ok()?,
            }
            for p in roxmltree::Document::parse(&xml).ok()?.descendants().filter(|e| e.tag_name().name() == "p") {
                text.extend(p.descendants().filter(|t| matches!(t.tag_name().name(), "t" | "tab" | "br")).map(|t| t.text().unwrap_or(" ")));
                text += "\n\n";
            }
        }
        at += 46 + name + extra + note;
    }
    (!text.trim().is_empty()).then_some(text)
}
