//! OCR layers: text recognized from a scan with page coordinates and per-word confidence. A
//! layer is a separate, attributed object derived from the scan (tool, version, configuration,
//! time, quality); it never replaces the scan, and a manually corrected transcription stays the
//! primary text.

use crate::error::{Code, Error, Result};
use serde::{Deserialize, Serialize};

pub const OCR_LAYER_SCHEMA: &str = "4eve.ocr-layer/1";
pub const OCR_LAYER_MEDIA_TYPE: &str = "application/vnd.4eve.ocr-layer+json";
pub const MAX_LAYER_WORDS: usize = 2_000_000;
/// Parsing limits for a layer file (larger than ordinary documents: one entry per word).
pub const LAYER_LIMITS: crate::strict_json::Limits =
    crate::strict_json::Limits { max_bytes: 256 * 1024 * 1024, max_depth: 16, max_string_bytes: 64 * 1024, max_entries: 8 * MAX_LAYER_WORDS };

/// Read and validate a layer from its bytes.
pub fn parse_layer(bytes: &[u8]) -> Result<OcrLayer> {
    let layer: OcrLayer = crate::strict_json::parse_typed(bytes, &LAYER_LIMITS)?;
    layer.validate()?;
    Ok(layer)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OcrLayer {
    pub schema: String,
    pub engine: OcrEngine,
    /// Languages the engine was asked to recognize, as BCP 47 tags.
    pub languages: Vec<String>,
    pub pages: Vec<OcrPage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OcrEngine {
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OcrPage {
    /// 1-based page number within the scan.
    pub number: u32,
    /// Size of the page image in pixels; boxes are in the same coordinates.
    pub width: u32,
    pub height: u32,
    pub lines: Vec<OcrLine>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OcrLine {
    /// `[left, top, right, bottom]` in pixels.
    pub bbox: [u32; 4],
    /// Paragraph number on the page; lines of one paragraph share it.
    #[serde(default)]
    pub paragraph: u32,
    pub words: Vec<OcrWord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OcrWord {
    pub text: String,
    pub bbox: [u32; 4],
    /// The engine's confidence, 0–100, when it reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<u8>,
}

fn invalid(message: String) -> Error {
    Error::new(Code::ImportInvalid, message)
}

fn check_box(b: [u32; 4], width: u32, height: u32, what: &str) -> Result<()> {
    if b[0] > b[2] || b[1] > b[3] || b[2] > width || b[3] > height {
        return Err(invalid(format!("{what} box {b:?} is outside its {width}x{height} page")));
    }
    Ok(())
}

impl OcrLayer {
    /// Structural rules: known schema, named engine, pages numbered from 1, boxes inside their
    /// page, words that are single-line, non-empty text, confidences within 0–100.
    pub fn validate(&self) -> Result<()> {
        if self.schema != OCR_LAYER_SCHEMA {
            return Err(Error::new(Code::SchemaUnsupportedVersion, format!("OCR layer schema {} is not {OCR_LAYER_SCHEMA}", self.schema)));
        }
        if self.engine.name.trim().is_empty() || self.engine.version.trim().is_empty() {
            return Err(invalid("an OCR layer names its engine and engine version".into()));
        }
        if self.pages.is_empty() {
            return Err(invalid("an OCR layer has at least one page".into()));
        }
        let mut words = 0usize;
        for (i, page) in self.pages.iter().enumerate() {
            if page.number as usize != i + 1 || page.width == 0 || page.height == 0 {
                return Err(invalid(format!("page {} is out of order or has no size", page.number)));
            }
            for line in &page.lines {
                check_box(line.bbox, page.width, page.height, "line")?;
                for word in &line.words {
                    check_box(word.bbox, page.width, page.height, "word")?;
                    if word.text.trim().is_empty() || word.text.chars().any(char::is_control) {
                        return Err(invalid(format!("a word on page {} is empty or contains control characters", page.number)));
                    }
                    if word.confidence.is_some_and(|c| c > 100) {
                        return Err(invalid(format!("a confidence on page {} exceeds 100", page.number)));
                    }
                    words += 1;
                }
            }
        }
        if words > MAX_LAYER_WORDS {
            return Err(Error::new(Code::ImportLimitExceeded, format!("{words} words exceed the limit of {MAX_LAYER_WORDS}")));
        }
        Ok(())
    }

    /// Plain text: words separated by spaces, lines by newlines, paragraphs by a blank line and
    /// pages by a form feed (as text extracted from PDFs).
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (i, page) in self.pages.iter().enumerate() {
            if i > 0 {
                out.push('\u{c}');
            }
            let mut paragraph = None;
            for line in page.lines.iter().filter(|l| !l.words.is_empty()) {
                match paragraph {
                    Some(p) if p != line.paragraph => out.push_str("\n\n"),
                    Some(_) => out.push('\n'),
                    None => {}
                }
                paragraph = Some(line.paragraph);
                out.push_str(&line.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "));
            }
            out.push('\n');
        }
        out
    }

    pub fn word_count(&self) -> usize {
        self.pages.iter().flat_map(|p| &p.lines).map(|l| l.words.len()).sum()
    }

    /// Mean word confidence in permille, when the engine reported confidences.
    pub fn mean_confidence_permille(&self) -> Option<u32> {
        let scores: Vec<u32> = self.pages.iter().flat_map(|p| &p.lines).flat_map(|l| &l.words).filter_map(|w| w.confidence).map(u32::from).collect();
        (!scores.is_empty()).then(|| (scores.iter().sum::<u32>() * 10 + scores.len() as u32 / 2) / scores.len() as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer() -> OcrLayer {
        let word = |text: &str, x: u32, c: u8| OcrWord { text: text.into(), bbox: [x, 10, x + 40, 30], confidence: Some(c) };
        OcrLayer {
            schema: OCR_LAYER_SCHEMA.into(),
            engine: OcrEngine { name: "test".into(), version: "1".into(), configuration: None },
            languages: vec!["en".into()],
            pages: vec![
                OcrPage {
                    number: 1,
                    width: 200,
                    height: 100,
                    lines: vec![
                        OcrLine { bbox: [0, 10, 200, 30], paragraph: 1, words: vec![word("GRAIN", 0, 90), word("l4", 50, 40)] },
                        OcrLine {
                            bbox: [0, 40, 200, 60],
                            paragraph: 1,
                            words: vec![OcrWord { text: "SACKS".into(), bbox: [0, 40, 40, 60], confidence: Some(80) }],
                        },
                        OcrLine {
                            bbox: [0, 70, 200, 90],
                            paragraph: 2,
                            words: vec![OcrWord { text: "MILLER".into(), bbox: [0, 70, 40, 90], confidence: None }],
                        },
                    ],
                },
                OcrPage { number: 2, width: 200, height: 100, lines: vec![OcrLine { bbox: [0, 0, 10, 10], paragraph: 1, words: vec![word("END", 0, 100)] }] },
            ],
        }
    }

    #[test]
    fn layers_render_text_with_line_paragraph_and_page_breaks_and_are_validated() {
        let l = layer();
        l.validate().expect("valid");
        assert_eq!(l.text(), "GRAIN l4\nSACKS\n\nMILLER\n\u{c}END\n");
        assert_eq!(l.word_count(), 5);
        assert_eq!(l.mean_confidence_permille(), Some(775));
        let mut outside = l.clone();
        outside.pages[0].lines[0].words[0].bbox = [0, 10, 500, 30];
        assert!(outside.validate().is_err(), "boxes stay inside the page");
        let mut order = l.clone();
        order.pages[1].number = 3;
        assert!(order.validate().is_err());
        let mut control = l;
        control.pages[0].lines[0].words[0].text = "A\nB".into();
        assert!(control.validate().is_err());
    }
}
