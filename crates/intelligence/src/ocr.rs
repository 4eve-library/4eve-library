//! OCR providers. Recognition runs locally: the built-in provider calls a Tesseract binary on
//! this machine, and any engine that writes hOCR can be used through [`parse_hocr`]. Results
//! become [`OcrLayer`]s (page coordinates and per-word confidence) plus plain text, both stored
//! as separately attributed objects derived from the scan.

use four_eve_core::error::{Code, Error, Result};
use four_eve_core::ocr::{OCR_LAYER_SCHEMA, OcrEngine, OcrLayer, OcrLine, OcrPage, OcrWord};
use std::path::{Path, PathBuf};
use std::process::Command;

pub trait OcrProvider {
    /// Engine name, version and the configuration used, recorded with every result.
    fn engine(&self, languages: &[String]) -> Result<OcrEngine>;
    /// Recognize one image in the given languages (BCP 47 tags).
    fn recognize(&self, image: &Path, languages: &[String]) -> Result<OcrLayer>;
}

/// Tesseract language codes for BCP 47 tags (the languages this project's demo and interface use,
/// and common European ones). Unknown tags are refused rather than guessed.
pub fn tesseract_language(tag: &str) -> Option<&'static str> {
    let primary = tag.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
    Some(match primary.as_str() {
        "en" => "eng",
        "ro" => "ron",
        "el" => "ell",
        "de" => "deu",
        "fr" => "fra",
        "it" => "ita",
        "es" => "spa",
        "pt" => "por",
        "hu" => "hun",
        "pl" => "pol",
        "cs" => "ces",
        "sk" => "slk",
        "bg" => "bul",
        "sr" => "srp",
        "hr" => "hrv",
        "uk" => "ukr",
        "ru" => "rus",
        "nl" => "nld",
        "la" => "lat",
        "tr" => "tur",
        _ => return None,
    })
}

fn codes(languages: &[String]) -> Result<String> {
    let mapped: Option<Vec<&str>> = languages.iter().map(|l| tesseract_language(l)).collect();
    match mapped {
        Some(c) if !c.is_empty() => Ok(c.join("+")),
        _ => Err(Error::new(Code::Usage, format!("choose OCR languages Tesseract knows (for example en, ro); got {languages:?}"))),
    }
}

/// A Tesseract binary on this machine (local inference; nothing leaves the machine).
pub struct Tesseract {
    pub binary: PathBuf,
    /// Extra arguments, for example `--psm 6`, recorded in the configuration.
    pub extra: Vec<String>,
}

impl Tesseract {
    pub fn version(&self) -> Result<String> {
        let out = Command::new(&self.binary)
            .arg("--version")
            .output()
            .map_err(|e| Error::new(Code::FeatureUnavailable, format!("cannot run {}: {e}; install Tesseract or pass --tesseract", self.binary.display())))?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        text.lines()
            .find_map(|l| l.trim().strip_prefix("tesseract ").map(|v| v.trim().to_owned()))
            .ok_or_else(|| Error::new(Code::FeatureUnavailable, format!("{} did not report a Tesseract version", self.binary.display())))
    }
}

impl OcrProvider for Tesseract {
    fn engine(&self, languages: &[String]) -> Result<OcrEngine> {
        let mut configuration = format!("languages={}; output=hocr", codes(languages)?);
        if !self.extra.is_empty() {
            configuration.push_str(&format!("; arguments={}", self.extra.join(" ")));
        }
        Ok(OcrEngine { name: "tesseract".to_owned(), version: self.version()?, configuration: Some(configuration) })
    }

    fn recognize(&self, image: &Path, languages: &[String]) -> Result<OcrLayer> {
        let engine = self.engine(languages)?;
        let out = Command::new(&self.binary)
            .arg(image)
            .arg("stdout")
            .arg("-l")
            .arg(codes(languages)?)
            .args(&self.extra)
            .arg("hocr")
            .output()
            .map_err(|e| Error::new(Code::FeatureUnavailable, format!("cannot run {}: {e}", self.binary.display())))?;
        if !out.status.success() {
            return Err(Error::new(Code::Internal, format!("Tesseract failed on {}: {}", image.display(), String::from_utf8_lossy(&out.stderr).trim())));
        }
        let hocr = String::from_utf8(out.stdout).map_err(|_| Error::new(Code::Internal, "Tesseract wrote output that is not UTF-8"))?;
        let mut layer = parse_hocr(&hocr, languages)?;
        layer.engine = engine;
        Ok(layer)
    }
}

/// Decode the XML entities hOCR uses.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(end) = tail.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let entity = &tail[1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut search = tag;
    while let Some(i) = search.find(name) {
        let before_ok = i == 0 || search[..i].ends_with(char::is_whitespace);
        let after = search[i + name.len()..].trim_start();
        if before_ok && after.starts_with('=') {
            let value = after[1..].trim_start();
            let quote = value.chars().next()?;
            if quote == '"' || quote == '\'' {
                let body = &value[1..];
                return body.find(quote).map(|end| decode_entities(&body[..end]));
            }
        }
        search = &search[i + name.len()..];
    }
    None
}

/// `bbox x0 y0 x1 y1` and `x_wconf N` from an hOCR title.
fn title_fields(title: &str) -> (Option<[u32; 4]>, Option<u8>) {
    let mut bbox = None;
    let mut conf = None;
    for part in title.split(';') {
        let mut words = part.split_whitespace();
        match words.next() {
            Some("bbox") => {
                let n: Vec<u32> = words.filter_map(|w| w.parse().ok()).collect();
                if n.len() == 4 {
                    bbox = Some([n[0], n[1], n[2], n[3]]);
                }
            }
            Some("x_wconf") => conf = words.next().and_then(|w| w.parse::<f32>().ok()).map(|c| c.clamp(0.0, 100.0).round() as u8),
            _ => {}
        }
    }
    (bbox, conf)
}

const LINE_CLASSES: [&str; 4] = ["ocr_line", "ocr_textfloat", "ocr_header", "ocr_caption"];

/// Parse hOCR (as written by Tesseract and other engines) into a layer. The engine named in the
/// `ocr-system` meta element is recorded; `languages` are the BCP 47 tags that were requested.
pub fn parse_hocr(hocr: &str, languages: &[String]) -> Result<OcrLayer> {
    let bad = |m: &str| Error::new(Code::ImportInvalid, format!("hOCR: {m}"));
    let mut engine = OcrEngine { name: "unknown".to_owned(), version: "unknown".to_owned(), configuration: None };
    let mut pages: Vec<OcrPage> = Vec::new();
    let mut paragraph = 0u32;
    // Element stack: (tag name, role) where role marks the hOCR elements we track.
    let mut stack: Vec<(String, &'static str)> = Vec::new();
    let mut word: Option<(OcrWord, usize)> = None;
    let mut rest = hocr;
    while let Some(lt) = rest.find('<') {
        if let Some((w, _)) = word.as_mut() {
            w.text.push_str(&rest[..lt]);
        }
        let tail = &rest[lt..];
        if tail.starts_with("<!--") {
            let end = tail.find("-->").ok_or_else(|| bad("unterminated comment"))?;
            rest = &tail[end + 3..];
            continue;
        }
        let gt = tail.find('>').ok_or_else(|| bad("unterminated tag"))?;
        let tag = &tail[1..gt];
        rest = &tail[gt + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            let name = name.trim().to_ascii_lowercase();
            if let Some(pos) = stack.iter().rposition(|(n, _)| *n == name) {
                let closed: Vec<(String, &str)> = stack.drain(pos..).collect();
                if closed.iter().any(|(_, role)| *role == "word") {
                    if let Some((mut w, page)) = word.take() {
                        w.text = decode_entities(w.text.trim()).split_whitespace().collect::<Vec<_>>().join(" ");
                        if !w.text.is_empty() {
                            if let Some(line) = pages.get_mut(page).and_then(|p| p.lines.last_mut()) {
                                line.words.push(w);
                            }
                        }
                    }
                }
            }
            continue;
        }
        let self_closing = tag.ends_with('/');
        let name: String = tag.trim_end_matches('/').split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        if name == "meta" && attribute(tag, "name").as_deref() == Some("ocr-system") {
            if let Some(content) = attribute(tag, "content") {
                let mut parts = content.trim().splitn(2, ' ');
                engine.name = parts.next().unwrap_or("unknown").to_owned();
                engine.version = parts.next().map(str::trim).filter(|v| !v.is_empty()).unwrap_or("unknown").to_owned();
            }
        }
        let class = attribute(tag, "class").unwrap_or_default();
        let classes: Vec<&str> = class.split_whitespace().collect();
        let title = attribute(tag, "title").unwrap_or_default();
        let (bbox, conf) = title_fields(&title);
        let mut role = "";
        if classes.contains(&"ocr_page") {
            let b = bbox.ok_or_else(|| bad("a page has no bbox"))?;
            pages.push(OcrPage { number: pages.len() as u32 + 1, width: b[2].max(1), height: b[3].max(1), lines: vec![] });
            role = "page";
        } else if classes.contains(&"ocr_par") {
            paragraph += 1;
            role = "par";
        } else if classes.iter().any(|c| LINE_CLASSES.contains(c)) {
            let page = pages.last_mut().ok_or_else(|| bad("a line outside a page"))?;
            page.lines.push(OcrLine { bbox: bbox.unwrap_or([0, 0, 0, 0]), paragraph, words: vec![] });
            role = "line";
        } else if classes.contains(&"ocrx_word") {
            let page = pages.len().checked_sub(1).ok_or_else(|| bad("a word outside a page"))?;
            if pages[page].lines.is_empty() {
                let b = bbox.unwrap_or([0, 0, 0, 0]);
                pages[page].lines.push(OcrLine { bbox: b, paragraph, words: vec![] });
            }
            word = Some((OcrWord { text: String::new(), bbox: bbox.unwrap_or([0, 0, 0, 0]), confidence: conf }, page));
            role = "word";
        }
        if !self_closing && !["br", "meta", "img", "link", "hr", "input"].contains(&name.as_str()) {
            stack.push((name, role));
        }
    }
    let mut layer = OcrLayer { schema: OCR_LAYER_SCHEMA.to_owned(), engine, languages: languages.to_vec(), pages };
    for page in &mut layer.pages {
        page.lines.retain(|l| !l.words.is_empty());
        // Clamp to the page: engines occasionally report boxes a pixel outside it.
        let (w, h) = (page.width, page.height);
        for line in &mut page.lines {
            line.bbox = clamp(line.bbox, w, h);
            for word in &mut line.words {
                word.bbox = clamp(word.bbox, w, h);
            }
        }
    }
    if layer.pages.is_empty() {
        return Err(bad("no ocr_page element"));
    }
    Ok(layer)
}

fn clamp(b: [u32; 4], w: u32, h: u32) -> [u32; 4] {
    let x0 = b[0].min(w);
    let y0 = b[1].min(h);
    [x0, y0, b[2].clamp(x0, w), b[3].clamp(y0, h)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shaped like Tesseract 5 output, including nested emphasis, entities and a comment.
    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Transitional//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd">
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="en" lang="en">
 <head>
  <title></title>
  <meta http-equiv="Content-Type" content="text/html;charset=utf-8"/>
  <meta name='ocr-system' content='tesseract 5.3.0' />
  <meta name='ocr-capabilities' content='ocr_page ocr_carea ocr_par ocr_line ocrx_word ocrp_wconf'/>
 </head>
 <body>
  <div class='ocr_page' id='page_1' title='image "mill.png"; bbox 0 0 640 250; ppageno 0; scan_res 70 70'>
   <div class='ocr_carea' id='block_1_1' title="bbox 24 20 455 230">
    <p class='ocr_par' id='par_1_1' lang='eng' title="bbox 24 20 455 83">
     <span class='ocr_line' id='line_1_1' title="bbox 24 20 455 41; baseline 0 -1; x_size 21">
      <span class='ocrx_word' id='word_1_1' title='bbox 24 20 167 41; x_wconf 91'>REGISTER</span>
      <span class='ocrx_word' id='word_1_2' title='bbox 186 20 221 41; x_wconf 47'><strong>Mlll</strong></span>
     </span>
     <!-- a comment <span class='ocrx_word'>not a word</span> -->
     <span class='ocr_line' id='line_1_2' title="bbox 24 62 239 83">
      <span class='ocrx_word' id='word_1_3' title='bbox 24 62 96 83; x_wconf 88'>GRAIN&amp;CO</span>
      <span class='ocrx_word' id='word_1_4' title='bbox 100 62 120 83; x_wconf 95'> </span>
     </span>
    </p>
    <p class='ocr_par' id='par_1_2' lang='eng' title="bbox 24 104 300 125">
     <span class='ocr_line' id='line_1_3' title="bbox 24 104 300 125">
      <span class='ocrx_word' id='word_1_5' title='bbox 24 104 300 251; x_wconf 120'>V&#x30;ICU</span>
     </span>
    </p>
   </div>
  </div>
 </body>
</html>"#;

    #[test]
    fn tesseract_hocr_becomes_a_valid_layer_with_text_boxes_and_confidence() {
        let layer = parse_hocr(SAMPLE, &["en".to_owned()]).expect("parse");
        layer.validate().expect("valid");
        assert_eq!(layer.engine.name, "tesseract");
        assert_eq!(layer.engine.version, "5.3.0");
        assert_eq!(layer.pages.len(), 1);
        assert_eq!((layer.pages[0].width, layer.pages[0].height), (640, 250));
        assert_eq!(layer.text(), "REGISTER Mlll\nGRAIN&CO\n\nV0ICU\n", "entities decoded, empty words dropped, comments ignored");
        let words: Vec<&OcrWord> = layer.pages[0].lines.iter().flat_map(|l| &l.words).collect();
        assert_eq!(words[1].confidence, Some(47));
        assert_eq!(words[0].bbox, [24, 20, 167, 41]);
        assert_eq!(words[3].confidence, Some(100), "confidences are clamped to 0..100");
        assert_eq!(words[3].bbox, [24, 104, 300, 250], "boxes are clamped to the page");
        assert_eq!(layer.pages[0].lines[2].paragraph, 2);
    }

    #[test]
    fn languages_map_to_tesseract_codes_or_are_refused() {
        assert_eq!(codes(&["en".into(), "ro-RO".into()]).expect("codes"), "eng+ron");
        assert!(codes(&["tlh".into()]).is_err());
        assert!(codes(&[]).is_err());
        assert!(parse_hocr("<html><body><p>no page</p></body></html>", &[]).is_err());
    }
}
