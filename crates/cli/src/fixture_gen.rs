//! Deterministic generators for demo fixtures: an accessible EPUB 3, a text PDF
//! and a simulated page scan (PNG) drawn with an original 5x7 bitmap font.

use four_eve_core::error::{Code, Error, Result};
use std::io::Write;

fn zip_err(e: impl std::fmt::Display) -> Error {
    Error::new(Code::Internal, format!("fixture generation: {e}"))
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Build an EPUB 3 with navigation, language tags and accessibility metadata.
/// `chapters` are (title, paragraphs). The package is deterministic (fixed timestamps).
pub fn epub(title: &str, author: &str, lang: &str, identifier: &str, chapters: &[(String, Vec<String>)]) -> Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let when = zip::DateTime::from_date_and_time(2026, 1, 1, 0, 0, 0).map_err(zip_err)?;
    let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).last_modified_time(when);
    let deflated = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).last_modified_time(when);
    let mut add = |name: &str, body: &str, options| -> Result<()> {
        zip.start_file(name, options).map_err(zip_err)?;
        zip.write_all(body.as_bytes()).map_err(zip_err)
    };
    add("mimetype", "application/epub+zip", stored)?;
    add(
        "META-INF/container.xml",
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n  <rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles>\n</container>\n",
        deflated,
    )?;
    let mut manifest = String::from(
        "    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n    <item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n",
    );
    let mut spine = String::new();
    let mut toc = String::new();
    for (i, (heading, paragraphs)) in chapters.iter().enumerate() {
        let file = format!("chapter-{}.xhtml", i + 1);
        manifest.push_str(&format!("    <item id=\"c{}\" href=\"{file}\" media-type=\"application/xhtml+xml\"/>\n", i + 1));
        spine.push_str(&format!("    <itemref idref=\"c{}\"/>\n", i + 1));
        toc.push_str(&format!("      <li><a href=\"{file}\">{}</a></li>\n", xml_escape(heading)));
        let body: String = paragraphs.iter().map(|p| format!("    <p>{}</p>\n", xml_escape(p))).collect();
        add(
            &format!("OEBPS/{file}"),
            &format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\">\n<head><title>{h}</title><link rel=\"stylesheet\" href=\"style.css\"/></head>\n<body>\n  <section epub:type=\"chapter\" role=\"doc-chapter\" aria-labelledby=\"h{n}\">\n    <h1 id=\"h{n}\">{h}</h1>\n{body}  </section>\n</body>\n</html>\n",
                h = xml_escape(heading),
                n = i + 1
            ),
            deflated,
        )?;
    }
    add("OEBPS/style.css", "body { font-family: serif; line-height: 1.5; margin: 0 5%; }\nh1 { font-size: 1.4em; }\np { margin: 0 0 1em; }\n", deflated)?;
    add(
        "OEBPS/nav.xhtml",
        &format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\">\n<head><title>Contents</title></head>\n<body>\n  <nav epub:type=\"toc\" id=\"toc\" role=\"doc-toc\" aria-label=\"Contents\">\n    <h1>Contents</h1>\n    <ol>\n{toc}    </ol>\n  </nav>\n  <nav epub:type=\"landmarks\" hidden=\"hidden\"><ol><li><a epub:type=\"bodymatter\" href=\"chapter-1.xhtml\">Start</a></li></ol></nav>\n</body>\n</html>\n"
        ),
        deflated,
    )?;
    add(
        "OEBPS/content.opf",
        &format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"uid\" xml:lang=\"{lang}\">\n  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n    <dc:identifier id=\"uid\">{id}</dc:identifier>\n    <dc:title>{t}</dc:title>\n    <dc:creator>{a}</dc:creator>\n    <dc:language>{lang}</dc:language>\n    <dc:rights>Demo fixture with test-only permission; not a public license.</dc:rights>\n    <meta property=\"dcterms:modified\">2026-01-01T00:00:00Z</meta>\n    <meta property=\"schema:accessMode\">textual</meta>\n    <meta property=\"schema:accessModeSufficient\">textual</meta>\n    <meta property=\"schema:accessibilityFeature\">structuralNavigation</meta>\n    <meta property=\"schema:accessibilityFeature\">tableOfContents</meta>\n    <meta property=\"schema:accessibilityFeature\">readingOrder</meta>\n    <meta property=\"schema:accessibilityHazard\">none</meta>\n    <meta property=\"schema:accessibilitySummary\">Text-only publication with headings, a table of contents and a logical reading order. Self-described; not independently certified.</meta>\n  </metadata>\n  <manifest>\n{manifest}  </manifest>\n  <spine>\n{spine}  </spine>\n</package>\n",
            id = xml_escape(identifier),
            t = xml_escape(title),
            a = xml_escape(author)
        ),
        deflated,
    )?;
    Ok(zip.finish().map_err(zip_err)?.into_inner())
}

fn pdf_escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '(' | ')' | '\\' => format!("\\{c}"),
            c if c.is_ascii() && !c.is_ascii_control() => c.to_string(),
            _ => "?".to_owned(),
        })
        .collect()
}

/// A small PDF 1.4 with real text (Helvetica, not embedded), one page per entry.
/// No scripts, actions, embedded files or encryption.
pub fn pdf(title: &str, pages: &[Vec<String>]) -> Vec<u8> {
    let mut objects: Vec<String> = Vec::new();
    let page_ids: Vec<usize> = (0..pages.len()).map(|i| 4 + i * 2).collect();
    objects.push("<< /Type /Catalog /Pages 2 0 R /Lang (en) /ViewerPreferences << /DisplayDocTitle true >> >>".into());
    objects.push(format!("<< /Type /Pages /Kids [{}] /Count {} >>", page_ids.iter().map(|i| format!("{i} 0 R")).collect::<Vec<_>>().join(" "), pages.len()));
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into());
    for (i, lines) in pages.iter().enumerate() {
        let mut stream = String::from("BT\n/F1 12 Tf\n15 TL\n72 740 Td\n");
        for line in lines {
            stream.push_str(&format!("({}) Tj T*\n", pdf_escape(line)));
        }
        stream.push_str("ET\n");
        objects
            .push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", page_ids[i] + 1));
        objects.push(format!("<< /Length {} >>\nstream\n{stream}endstream", stream.len()));
    }
    objects.push(format!("<< /Title ({}) /Producer (4Eve Library fixture generator) >>", pdf_escape(title)));
    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R /Info {} 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1, objects.len()).as_bytes());
    out
}

/// Original 5x7 glyphs (rows top to bottom, 5 bits each).
fn glyph(c: char) -> [u8; 7] {
    match c.to_ascii_uppercase() {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 2, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 17, 25, 21, 19, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [31, 2, 4, 2, 1, 17, 14],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 30, 1, 1, 17, 14],
        '6' => [6, 8, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 2, 12],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        ',' => [0, 0, 0, 0, 12, 4, 8],
        ':' => [0, 12, 12, 0, 12, 12, 0],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        _ => [0; 7],
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + u32::from(x)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

/// Render lines of text as a grayscale "scan" with deterministic speckle, skew and a stain.
pub fn scan_png(lines: &[&str], seed: u32) -> Vec<u8> {
    let scale = 3usize;
    let width = 640usize;
    let height = 40 + lines.len() * 7 * scale * 2;
    let mut pixels = vec![236u8; width * height];
    let mut state = seed;
    let mut rand = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state >> 8
    };
    for (row, line) in lines.iter().enumerate() {
        let top = 20 + row * 7 * scale * 2;
        for (col, ch) in line.chars().enumerate() {
            let g = glyph(ch);
            let left = 24 + col * 6 * scale;
            for (gy, bits) in g.iter().enumerate() {
                for gx in 0..5 {
                    if bits & (1 << (4 - gx)) == 0 {
                        continue;
                    }
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let x = left + gx * scale + dx + (top + gy * scale + dy) / 60;
                            let y = top + gy * scale + dy;
                            if x < width && y < height && rand() % 100 > 6 {
                                pixels[y * width + x] = 40 + (rand() % 40) as u8;
                            }
                        }
                    }
                }
            }
        }
    }
    for p in pixels.iter_mut() {
        if rand() % 1000 < 4 {
            *p = 90;
        }
    }
    for y in 0..height {
        for x in 0..width {
            let (dx, dy) = (x as i64 - 520, y as i64 - 30);
            if dx * dx + dy * dy < 900 {
                let p = &mut pixels[y * width + x];
                *p = p.saturating_sub(30);
            }
        }
    }
    let mut raw = Vec::with_capacity((width + 1) * height);
    for y in 0..height {
        raw.push(0u8);
        raw.extend_from_slice(&pixels[y * width..(y + 1) * width]);
    }
    let mut z = vec![0x78, 0x01];
    for (i, chunk) in raw.chunks(65_535).enumerate() {
        let last = (i + 1) * 65_535 >= raw.len();
        z.push(u8::from(last));
        let len = chunk.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(chunk);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        png.extend_from_slice(&body);
        png.extend_from_slice(&crc32(&body).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 0, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"tEXt", b"Comment\0Simulated scan generated for the 4Eve Library demo collection");
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    png
}

/// The OCR layer of a scan drawn by [`scan_png`]. The boxes are exact, computed from the same
/// geometry (skew included); the text is `ocr_text`, one line per scan line and word for word,
/// with whatever recognition errors the fixture shows; confidences are simulated, lower where a
/// word differs from what was drawn. No OCR engine is run, and the layer's engine says so.
pub fn scan_ocr_layer(lines: &[&str], ocr_text: &str) -> Result<four_eve_core::ocr::OcrLayer> {
    use four_eve_core::ocr::{OCR_LAYER_SCHEMA, OcrEngine, OcrLayer, OcrLine, OcrPage, OcrWord};
    let scale = 3u32;
    let width = 640u32;
    let height = 40 + lines.len() as u32 * 7 * scale * 2;
    let recognized: Vec<&str> = ocr_text.lines().collect();
    if recognized.len() != lines.len() {
        return Err(Error::new(Code::Internal, "fixture OCR text needs one line per scan line"));
    }
    let mut out = Vec::new();
    let mut n = 0u32;
    for (row, (drawn, read)) in lines.iter().zip(&recognized).enumerate() {
        let top = 20 + row as u32 * 7 * scale * 2;
        let bottom = top + 7 * scale;
        let read_words: Vec<&str> = read.split(' ').collect();
        let drawn_words: Vec<&str> = drawn.split(' ').collect();
        if read_words.len() != drawn_words.len() {
            return Err(Error::new(Code::Internal, format!("fixture OCR line {} needs one word per drawn word", row + 1)));
        }
        let mut words = Vec::new();
        let mut col = 0u32;
        for (drawn_word, text) in drawn_words.iter().zip(&read_words) {
            let len = drawn_word.chars().count() as u32;
            // Same pixels as `scan_png`: 5x7 glyphs on a 6-column grid, slanted by y / 60.
            let left = 24 + col * 6 * scale + top / 60;
            let right = 24 + (col + len - 1) * 6 * scale + 5 * scale + (bottom - 1) / 60;
            n += 1;
            let confidence = if text == drawn_word { 84 + (n * 7) % 14 } else { 31 + (n * 11) % 32 };
            words.push(OcrWord { text: (*text).to_owned(), bbox: [left, top, right.min(width), bottom], confidence: Some(confidence as u8) });
            col += len + 1;
        }
        let (first, last) = (words.first().map_or(0, |w| w.bbox[0]), words.last().map_or(0, |w| w.bbox[2]));
        out.push(OcrLine { bbox: [first, top, last, bottom], paragraph: 1, words });
    }
    let layer = OcrLayer {
        schema: OCR_LAYER_SCHEMA.to_owned(),
        engine: OcrEngine {
            name: "simulated-ocr".to_owned(),
            version: "fixture-1".to_owned(),
            configuration: Some("language=en; written for the fixture: no OCR engine was run; word boxes computed from the scan generator".to_owned()),
        },
        languages: vec!["en".to_owned()],
        pages: vec![OcrPage { number: 1, width, height, lines: out }],
    };
    layer.validate()?;
    Ok(layer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generators_are_deterministic_and_valid() {
        let ch = vec![("One".to_owned(), vec!["Hello & welcome.".to_owned()])];
        let a = epub("T", "A", "en", "urn:x", &ch).expect("epub");
        assert_eq!(a, epub("T", "A", "en", "urn:x", &ch).expect("epub"));
        assert_eq!(&a[30..38], b"mimetype");
        let p = pdf("T", &[vec!["Hello (world)".into()]]);
        assert!(p.starts_with(b"%PDF-1.4") && p.ends_with(b"%%EOF\n"));
        let s = scan_png(&["REGISTER 1887"], 7);
        assert_eq!(s, scan_png(&["REGISTER 1887"], 7));
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn the_simulated_ocr_layer_matches_the_drawn_scan_and_its_text() {
        use crate::demo_texts as t;
        let layer = scan_ocr_layer(&t::MILL_SCAN_LINES, t::MILL_OCR).expect("layer");
        assert_eq!(layer.text(), t::MILL_OCR, "the layer and the OCR text are one recognition");
        let png = scan_png(&t::MILL_SCAN_LINES, 1887);
        let size = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().expect("u32"));
        assert_eq!((layer.pages[0].width, layer.pages[0].height), (size(16), size(20)), "the page is the scan's size");
        let words: Vec<_> = layer.pages[0].lines.iter().flat_map(|l| &l.words).collect();
        assert_eq!(words.len(), 19);
        assert_eq!(words[0].bbox, [24, 20, 24 + 7 * 18 + 15, 41], "REG1STER: eight glyphs from x = 24");
        let unsure: Vec<&str> = words.iter().filter(|w| w.confidence < Some(70)).map(|w| w.text.as_str()).collect();
        assert_eq!(unsure, ["REG1STER", "Mlll", "GRA1N", "RECE1VED:", "l4", "FL0UR", "SACK5", "V0ICU"], "the misread words are the uncertain ones");
        assert!(scan_ocr_layer(&["ONE TWO"], "ONE\n").is_err(), "one word per drawn word");
    }
}
