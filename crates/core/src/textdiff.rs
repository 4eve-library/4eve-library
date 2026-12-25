//! Page-level comparison of two texts of one edition (ING-12), for example machine OCR and its
//! corrected transcription, or two successive corrections. Pages are separated by form feeds
//! (as in text extracted from PDFs and in OCR layers); within a page the texts are compared word
//! by word. Offsets count Unicode characters from the start of each whole text, as citations do.

use serde::{Deserialize, Serialize};

/// Word-by-word comparison of one page costs `words_a × words_b`; larger pages are reported as
/// changed as a whole instead of being compared approximately.
pub const MAX_PAGE_CELLS: usize = 4_000_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comparison {
    pub pages: Vec<PageComparison>,
    pub words_a: usize,
    pub words_b: usize,
    /// Words that are the same, in the same order, in both texts.
    pub unchanged: usize,
    pub changed_pages: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageComparison {
    /// 1-based page number.
    pub page: u32,
    pub words_a: usize,
    pub words_b: usize,
    pub unchanged: usize,
    /// The page was too large to compare word by word and is reported as one change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_page: bool,
    pub changes: Vec<Change>,
}

/// One difference: `a` (possibly empty) in the first text became `b` (possibly empty).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub a: String,
    pub b: String,
    pub a_start: usize,
    pub a_end: usize,
    pub b_start: usize,
    pub b_end: usize,
}

/// A word: maximal run of non-whitespace characters, with character offsets in the whole text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Word<'a> {
    text: &'a str,
    start: usize,
    end: usize,
}

/// Split a text into pages of words, keeping character offsets relative to the whole text.
fn pages(text: &str) -> Vec<(Vec<Word<'_>>, usize)> {
    let mut out = vec![(Vec::new(), 0usize)];
    let mut word_start: Option<(usize, usize)> = None;
    let mut chars = 0usize;
    for (byte, c) in text.char_indices() {
        if c.is_whitespace() {
            if let Some((b0, c0)) = word_start.take() {
                out.last_mut().expect("page").0.push(Word { text: &text[b0..byte], start: c0, end: chars });
            }
            if c == '\u{c}' {
                out.push((Vec::new(), chars + 1));
            }
        } else if word_start.is_none() {
            word_start = Some((byte, chars));
        }
        chars += 1;
    }
    if let Some((b0, c0)) = word_start {
        out.last_mut().expect("page").0.push(Word { text: &text[b0..], start: c0, end: chars });
    }
    out
}

fn span(text_chars: &[char], start: usize, end: usize) -> String {
    text_chars[start..end].iter().collect()
}

/// Compare two texts page by page and word by word.
pub fn compare(a: &str, b: &str) -> Comparison {
    let (pa, pb) = (pages(a), pages(b));
    let (ca, cb): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut out = Comparison { pages: Vec::new(), words_a: 0, words_b: 0, unchanged: 0, changed_pages: 0 };
    for i in 0..pa.len().max(pb.len()) {
        let empty = (Vec::new(), 0usize);
        let (wa, start_a) = pa.get(i).unwrap_or(&empty);
        let (wb, start_b) = pb.get(i).unwrap_or(&empty);
        // A page missing from one text compares as empty at the end of that text.
        let (start_a, start_b) = (if i < pa.len() { *start_a } else { ca.len() }, if i < pb.len() { *start_b } else { cb.len() });
        let page = compare_page(i as u32 + 1, wa, wb, (start_a, start_b), (&ca, &cb));
        out.words_a += page.words_a;
        out.words_b += page.words_b;
        out.unchanged += page.unchanged;
        if !page.changes.is_empty() {
            out.changed_pages += 1;
        }
        out.pages.push(page);
    }
    out
}

fn compare_page(number: u32, wa: &[Word<'_>], wb: &[Word<'_>], starts: (usize, usize), texts: (&[char], &[char])) -> PageComparison {
    let (ca, cb) = texts;
    let mut page = PageComparison { page: number, words_a: wa.len(), words_b: wb.len(), unchanged: 0, whole_page: false, changes: Vec::new() };
    let end = |w: &[Word<'_>], start: usize| w.last().map_or(start, |x| x.end);
    let first = |w: &[Word<'_>], start: usize| w.first().map_or(start, |x| x.start);
    if wa.len().saturating_mul(wb.len()) > MAX_PAGE_CELLS {
        page.whole_page = true;
        let identical = wa.len() == wb.len() && wa.iter().zip(wb).all(|(x, y)| x.text == y.text);
        if identical {
            page.unchanged = wa.len();
        } else {
            let (a0, a1, b0, b1) = (first(wa, starts.0), end(wa, starts.0), first(wb, starts.1), end(wb, starts.1));
            page.changes.push(Change { a: span(ca, a0, a1), b: span(cb, b0, b1), a_start: a0, a_end: a1, b_start: b0, b_end: b1 });
        }
        return page;
    }
    // Longest common subsequence of words, by dynamic programming from the end.
    let (n, m) = (wa.len(), wb.len());
    let mut table = vec![0u32; (n + 1) * (m + 1)];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i * (m + 1) + j] =
                if wa[i].text == wb[j].text { table[(i + 1) * (m + 1) + j + 1] + 1 } else { table[(i + 1) * (m + 1) + j].max(table[i * (m + 1) + j + 1]) };
        }
    }
    let (mut i, mut j) = (0usize, 0usize);
    let mut pending: Option<(usize, usize, usize, usize)> = None;
    let flush = |pending: &mut Option<(usize, usize, usize, usize)>, changes: &mut Vec<Change>, i: usize, j: usize| {
        if let Some((i0, j0, a_pos, b_pos)) = pending.take() {
            let (a0, a1) = if i > i0 { (wa[i0].start, wa[i - 1].end) } else { (a_pos, a_pos) };
            let (b0, b1) = if j > j0 { (wb[j0].start, wb[j - 1].end) } else { (b_pos, b_pos) };
            changes.push(Change { a: span(ca, a0, a1), b: span(cb, b0, b1), a_start: a0, a_end: a1, b_start: b0, b_end: b1 });
        }
    };
    let position = |w: &[Word<'_>], k: usize, start: usize| if k < w.len() { w[k].start } else { end(w, start) };
    while i < n || j < m {
        if i < n && j < m && wa[i].text == wb[j].text {
            flush(&mut pending, &mut page.changes, i, j);
            page.unchanged += 1;
            i += 1;
            j += 1;
            continue;
        }
        if pending.is_none() {
            pending = Some((i, j, position(wa, i, starts.0), position(wb, j, starts.1)));
        }
        if j < m && (i == n || table[i * (m + 1) + j + 1] >= table[(i + 1) * (m + 1) + j]) {
            j += 1;
        } else {
            i += 1;
        }
    }
    flush(&mut pending, &mut page.changes, i, j);
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrections_are_found_word_by_word_with_character_offsets() {
        let ocr = "REG1STER OF THE OLD Mlll\n1887 MARCH 3\n";
        let fixed = "REGISTER OF THE OLD MILL\n1887 MARCH 3\n";
        let c = compare(ocr, fixed);
        assert_eq!((c.words_a, c.words_b, c.unchanged, c.changed_pages), (8, 8, 6, 1));
        let changes = &c.pages[0].changes;
        assert_eq!(changes.len(), 2);
        assert_eq!((changes[0].a.as_str(), changes[0].b.as_str(), changes[0].a_start, changes[0].a_end), ("REG1STER", "REGISTER", 0, 8));
        assert_eq!((changes[1].a.as_str(), changes[1].b.as_str(), changes[1].b_start, changes[1].b_end), ("Mlll", "MILL", 20, 24));
    }

    #[test]
    fn insertions_deletions_pages_and_non_ascii_text_are_located() {
        let a = "Ana are mere.\u{c}Pagina doi rămâne.";
        let b = "Ana are multe mere.\u{c}Pagina doi.\u{c}O pagină nouă";
        let c = compare(a, b);
        assert_eq!(c.pages.len(), 3);
        let p1 = &c.pages[0].changes;
        assert_eq!((p1[0].a.as_str(), p1[0].b.as_str()), ("", "multe"), "an insertion has an empty first side");
        assert_eq!((p1[0].a_start, p1[0].a_end, p1[0].b_start, p1[0].b_end), (8, 8, 8, 13));
        let p2 = &c.pages[1].changes;
        assert_eq!((p2[0].a.as_str(), p2[0].b.as_str()), ("doi rămâne.", "doi."));
        let chars: Vec<char> = a.chars().collect();
        assert_eq!(chars[p2[0].a_start..p2[0].a_end].iter().collect::<String>(), "doi rămâne.", "offsets count characters, not bytes");
        assert_eq!((c.pages[2].words_a, c.pages[2].words_b, c.pages[2].changes[0].b.as_str()), (0, 3, "O pagină nouă"), "a page only one text has");
        assert_eq!(compare("same text", "same\ntext").changed_pages, 0, "line breaks are not changes");
    }
}
