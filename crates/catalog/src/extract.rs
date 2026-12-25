//! Text extraction for indexing. Bounded, never executes document content.

use std::io::Read;

pub const MAX_ZIP_ENTRIES: usize = 2000;
pub const MAX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_RATIO: u64 = 200;

/// Extract readable text from exact artifact bytes, or `None` when unsupported.
pub fn extract_text(media_type: &str, bytes: &[u8]) -> Option<String> {
    let base = media_type.split(';').next().unwrap_or("").trim();
    match base {
        "text/plain" | "text/markdown" => std::str::from_utf8(bytes).ok().map(str::to_owned),
        "application/epub+zip" => extract_epub(bytes),
        _ => None,
    }
}

/// Strip markup from XHTML, skipping script and style elements, decoding basic entities.
pub fn strip_markup(xhtml: &str) -> String {
    let mut out = String::with_capacity(xhtml.len() / 2);
    let mut rest = xhtml;
    while let Some(start) = rest.find('<') {
        out.push_str(&decode_entities(&rest[..start]));
        let after = &rest[start..];
        let lower: String = after.chars().take(8).collect::<String>().to_ascii_lowercase();
        let skip_to = if lower.starts_with("<script") {
            after.to_ascii_lowercase().find("</script>").map(|i| i + 9)
        } else if lower.starts_with("<style") {
            after.to_ascii_lowercase().find("</style>").map(|i| i + 8)
        } else if after.starts_with("<!--") {
            after.find("-->").map(|i| i + 3)
        } else {
            after.find('>').map(|i| i + 1)
        };
        match skip_to {
            Some(n) => {
                out.push(' ');
                rest = &after[n..];
            }
            None => {
                rest = "";
            }
        }
    }
    out.push_str(&decode_entities(rest));
    out
}

fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(end) = tail.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let name = &tail[1..end];
        let decoded = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if name.starts_with("#x") || name.starts_with("#X") => u32::from_str_radix(&name[2..], 16).ok().and_then(char::from_u32),
            _ if name.starts_with('#') => name[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

fn extract_epub(bytes: &[u8]) -> Option<String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return None;
    }
    let mut names: Vec<String> = archive.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).collect();
    names.sort();
    let mut total = 0u64;
    let mut out = String::new();
    for name in names {
        let lower = name.to_ascii_lowercase();
        if !(lower.ends_with(".xhtml") || lower.ends_with(".html") || lower.ends_with(".htm")) || lower.contains("nav.") {
            continue;
        }
        let entry = archive.by_name(&name).ok()?;
        let compressed = entry.compressed_size().max(1);
        if entry.size() > MAX_ENTRY_BYTES || entry.size() / compressed > MAX_RATIO {
            return None;
        }
        total += entry.size();
        if total > MAX_TOTAL_BYTES {
            return None;
        }
        let mut text = String::new();
        entry.take(MAX_ENTRY_BYTES).read_to_string(&mut text).ok()?;
        out.push_str(&strip_markup(&text));
        out.push('\n');
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_markup_and_scripts() {
        let html = "<html><head><style>p{}</style><script>alert('x')</script></head><body><p>Lamp &amp; shelf &#x21;</p><!-- c --></body></html>";
        let text = strip_markup(html);
        assert!(text.contains("Lamp & shelf !"));
        assert!(!text.contains("alert"));
        assert!(!text.contains("p{}"));
    }
}
