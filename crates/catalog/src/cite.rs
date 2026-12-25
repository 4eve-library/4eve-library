//! Citations for an exact edition and release, with an optional stable locator.

use four_eve_core::model::{EditionRecord, ReleaseDoc, WorkRecord};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CitationFormat {
    Text,
    Bibtex,
    Ris,
    CslJson,
}

impl CitationFormat {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text.to_ascii_lowercase().as_str() {
            "text" | "plain" => Self::Text,
            "bibtex" | "bib" => Self::Bibtex,
            "ris" => Self::Ris,
            "csl-json" | "csl" | "json" => Self::CslJson,
            _ => return None,
        })
    }

    pub fn media_type(self) -> &'static str {
        match self {
            Self::Text => "text/plain; charset=utf-8",
            Self::Bibtex => "application/x-bibtex; charset=utf-8",
            Self::Ris => "application/x-research-info-systems; charset=utf-8",
            Self::CslJson => "application/vnd.citationstyles.csl+json",
        }
    }
}

pub struct CitationInput<'a> {
    pub edition: &'a EditionRecord,
    pub work: Option<&'a WorkRecord>,
    pub release: &'a ReleaseDoc,
    pub release_sha256: &'a str,
    /// For example `page=12` or `pos=3.14`.
    pub locator: Option<&'a str>,
}

/// Stable locator: `4eve:<collection>/<edition>@<release>[#locator]`.
pub fn stable_locator(input: &CitationInput<'_>) -> String {
    let base = format!("4eve:{}/{}@{}", input.release.collection.id, input.edition.id, input.release.sequence);
    match input.locator {
        Some(l) if !l.is_empty() => format!("{base}#{l}"),
        _ => base,
    }
}

fn authors(input: &CitationInput<'_>) -> Vec<String> {
    let mut names: Vec<String> = input.edition.contributors.iter().filter(|c| c.role == "author").map(|c| c.name.clone()).collect();
    if names.is_empty() {
        if let Some(w) = input.work {
            names = w.contributors.iter().filter(|c| c.role == "author").map(|c| c.name.clone()).collect();
        }
    }
    names
}

fn others(input: &CitationInput<'_>, role: &str) -> Vec<String> {
    input.edition.contributors.iter().filter(|c| c.role == role).map(|c| c.name.clone()).collect()
}

fn isbn(input: &CitationInput<'_>) -> Option<String> {
    input.edition.identifiers.iter().find(|i| i.scheme.eq_ignore_ascii_case("isbn")).map(|i| i.value.clone())
}

fn bib_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '{' | '}' | '\\' | '%' | '&' | '#' | '_' | '$' | '~' | '^' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

fn ris_clean(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

fn cite_key(input: &CitationInput<'_>) -> String {
    let author = authors(input).first().map(|a| a.split_whitespace().last().unwrap_or(a).to_owned()).unwrap_or_else(|| "anon".to_owned());
    let year = input.edition.date.year().map(|y| y.to_string()).unwrap_or_else(|| "nd".to_owned());
    let word = input.edition.title.split_whitespace().next().unwrap_or("item").to_owned();
    let raw = format!("{author}{year}{word}");
    crate::normalize::fold(&raw).replace(' ', "").chars().filter(char::is_ascii_alphanumeric).collect()
}

pub fn render(format: CitationFormat, input: &CitationInput<'_>) -> String {
    let e = input.edition;
    let year = e.date.year();
    let locator = stable_locator(input);
    let collection = &input.release.collection.title;
    match format {
        CitationFormat::Text => {
            let mut parts = Vec::new();
            let a = authors(input);
            if !a.is_empty() {
                parts.push(format!("{}.", a.join(", ")));
            }
            parts.push(format!("{}.", e.title));
            let tr = others(input, "translator");
            if !tr.is_empty() {
                parts.push(format!("Translated by {}.", tr.join(", ")));
            }
            if let Some(s) = &e.edition_statement {
                parts.push(format!("{s}."));
            }
            let imprint: Vec<String> = [e.place.clone(), e.publisher.clone()].into_iter().flatten().collect();
            let date = year.map_or_else(|| "n.d.".to_owned(), |y| y.to_string());
            if imprint.is_empty() {
                parts.push(format!("{date}."));
            } else {
                parts.push(format!("{}, {date}.", imprint.join(": ")));
            }
            parts.push(format!(
                "4Eve Library, {collection}, release {} (sha256:{}). {locator}",
                input.release.sequence,
                &input.release_sha256[..16.min(input.release_sha256.len())]
            ));
            parts.join(" ")
        }
        CitationFormat::Bibtex => {
            let mut fields = vec![("title", bib_escape(&e.title))];
            let a = authors(input);
            if !a.is_empty() {
                fields.push(("author", a.iter().map(|x| bib_escape(x)).collect::<Vec<_>>().join(" and ")));
            }
            let tr = others(input, "translator");
            if !tr.is_empty() {
                fields.push(("translator", tr.iter().map(|x| bib_escape(x)).collect::<Vec<_>>().join(" and ")));
            }
            if let Some(y) = year {
                fields.push(("year", y.to_string()));
            }
            if let Some(p) = &e.publisher {
                fields.push(("publisher", bib_escape(p)));
            }
            if let Some(p) = &e.place {
                fields.push(("address", bib_escape(p)));
            }
            if let Some(s) = &e.edition_statement {
                fields.push(("edition", bib_escape(s)));
            }
            if let Some(i) = isbn(input) {
                fields.push(("isbn", bib_escape(&i)));
            }
            fields.push(("language", e.language.clone()));
            fields.push(("note", bib_escape(&format!("4Eve Library, {collection}, release {}; {locator}", input.release.sequence))));
            let body: Vec<String> = fields.iter().map(|(k, v)| format!("  {k} = {{{v}}}")).collect();
            format!("@book{{{},\n{}\n}}\n", cite_key(input), body.join(",\n"))
        }
        CitationFormat::Ris => {
            let mut lines = vec!["TY  - BOOK".to_owned(), format!("TI  - {}", ris_clean(&e.title))];
            for a in authors(input) {
                lines.push(format!("AU  - {}", ris_clean(&a)));
            }
            for t in others(input, "translator") {
                lines.push(format!("A4  - {}", ris_clean(&t)));
            }
            if let Some(y) = year {
                lines.push(format!("PY  - {y}"));
            }
            if let Some(p) = &e.publisher {
                lines.push(format!("PB  - {}", ris_clean(p)));
            }
            if let Some(p) = &e.place {
                lines.push(format!("CY  - {}", ris_clean(p)));
            }
            if let Some(s) = &e.edition_statement {
                lines.push(format!("ET  - {}", ris_clean(s)));
            }
            if let Some(i) = isbn(input) {
                lines.push(format!("SN  - {}", ris_clean(&i)));
            }
            lines.push(format!("LA  - {}", e.language));
            lines.push(format!("DB  - 4Eve Library: {}", ris_clean(collection)));
            lines.push(format!("N1  - Release {}; {locator}", input.release.sequence));
            lines.push("ER  - ".to_owned());
            format!("{}\n", lines.join("\n"))
        }
        CitationFormat::CslJson => {
            let mut item = json!({
                "id": e.id,
                "type": "book",
                "title": e.title,
                "language": e.language,
                "archive": format!("4Eve Library: {collection}"),
                "archive_location": locator,
                "note": format!("Release {} sha256:{}", input.release.sequence, input.release_sha256),
            });
            let a: Vec<serde_json::Value> = authors(input).into_iter().map(|n| json!({"literal": n})).collect();
            if !a.is_empty() {
                item["author"] = json!(a);
            }
            let tr: Vec<serde_json::Value> = others(input, "translator").into_iter().map(|n| json!({"literal": n})).collect();
            if !tr.is_empty() {
                item["translator"] = json!(tr);
            }
            if let Some(y) = year {
                item["issued"] = json!({"date-parts": [[y]]});
            }
            if let Some(p) = &e.publisher {
                item["publisher"] = json!(p);
            }
            if let Some(p) = &e.place {
                item["publisher-place"] = json!(p);
            }
            if let Some(s) = &e.edition_statement {
                item["edition"] = json!(s);
            }
            if let Some(i) = isbn(input) {
                item["ISBN"] = json!(i);
            }
            serde_json::to_string_pretty(&json!([item])).unwrap_or_default() + "\n"
        }
    }
}
