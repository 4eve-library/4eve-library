//! Citable passages: extracted text split at paragraph boundaries into passages of at most
//! `max_words` words, each with its number, character offsets and page (when the text marks
//! pages with form feeds, as PDF extraction does).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Passage {
    pub edition_id: String,
    pub artifact_id: String,
    pub work_id: String,
    pub title: String,
    pub language: String,
    /// The artifact's role (`original`, `transcription`, `ocr`, ...).
    pub role: String,
    /// Uncorrected machine OCR: quoted with a warning, and a checked text of the same edition
    /// is preferred.
    #[serde(default)]
    pub uncertain: bool,
    /// 1-based position of the passage within the artifact's text.
    pub number: u32,
    pub page: Option<u32>,
    /// Character (not byte) offsets in the extracted text.
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// SHA-256 of the passage text, so that a citation can be checked later.
    pub sha256: String,
}

/// Character ranges and pages of the passages of `text`.
pub fn split(text: &str, max_words: usize) -> Vec<(usize, usize, Option<u32>)> {
    let chars: Vec<char> = text.chars().collect();
    let has_pages = chars.contains(&'\u{c}');
    let page_at = |pos: usize| -> Option<u32> { has_pages.then(|| 1 + chars[..pos].iter().filter(|c| **c == '\u{c}').count() as u32) };
    let min_words = (max_words / 3).max(1);
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let (mut words, mut in_word, mut newlines) = (0usize, false, 0usize);
    for (i, &c) in chars.iter().enumerate() {
        if c == '\n' {
            newlines += 1;
        } else if !c.is_whitespace() {
            newlines = 0;
        }
        if let Some(s) = start {
            let at_break = newlines >= 2 || c == '\u{c}';
            let starts_word = c.is_alphanumeric() && !in_word;
            // Cut at a paragraph or page break once a passage has some substance, or before a
            // word that would exceed the limit; never inside a word.
            if (at_break && words >= min_words) || (starts_word && words >= max_words) {
                out.push((s, i, page_at(s)));
                start = None;
                words = 0;
            }
        }
        if c.is_alphanumeric() {
            if start.is_none() {
                start = Some(i);
            }
            if !in_word {
                words += 1;
            }
            in_word = true;
        } else {
            in_word = false;
        }
    }
    if let Some(s) = start {
        out.push((s, chars.len(), page_at(s)));
    }
    out.into_iter()
        .map(|(s, mut e, p)| {
            while e > s && chars[e - 1].is_whitespace() {
                e -= 1;
            }
            (s, e, p)
        })
        .filter(|(s, e, _)| e > s)
        .collect()
}
/// The substring of `text` between character offsets.
pub fn slice(text: &str, start: usize, end: usize) -> String {
    text.chars().skip(start).take(end - start).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passages_follow_paragraphs_and_pages_and_keep_exact_offsets() {
        let text = "First paragraph one two three four.\n\nSecond paragraph five six seven eight.\u{c}Third on page two nine ten.";
        let parts = split(text, 6);
        assert_eq!(parts.len(), 3, "{parts:?}");
        assert_eq!(slice(text, parts[0].0, parts[0].1), "First paragraph one two three four.");
        assert_eq!(parts[2].2, Some(2), "the form feed starts page 2");
        let long: String = (0..50).map(|i| format!("w{i} ")).collect();
        assert!(split(&long, 20).len() >= 2, "long paragraphs are cut at the word limit");
    }
}
