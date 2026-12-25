//! Adapters from library metadata to an import folder: CSV, MARC 21 records in MARCXML, Dublin
//! Core, OAI-PMH responses that carry either, OPDS 1 catalog feeds and IIIF Presentation 2 or 3
//! manifests (docs/CURATOR.md §3), and folders of OAI-PMH pages saved by `4eve harvest`. The
//! result is a new folder holding `4eve-import.json` and verified copies of the files it lists, to
//! read and then stage with `4eve import`, which applies every import check. Nothing is staged or
//! published here, and nothing is downloaded.
//!
//! Rights are never inferred from a record: every edition receives the curator's rights template.
//! A record's own rights note (MARC 506/540, `dc:rights`) is kept in its provenance for reviewers.

use crate::import::{IMPORT_SCHEMA, MANIFEST_NAME, check_manifest, detect_media_type};
use four_eve_core::clock::Timestamp;
use four_eve_core::digest::{Sha256Digest, hash_file};
use four_eve_core::error::{Code, Error, Finding, Result};
use four_eve_core::fsutil::{copy_verified, is_occupied, write_new};
use four_eve_core::ids::validate_language_tag;
use four_eve_core::paths::RelPath;
use four_eve_core::strict_json::{self, Limits};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Source formats `4eve convert` reads.
pub const FORMATS: [&str; 6] = ["csv", "marcxml", "dc", "oai-pmh", "opds", "iiif"];
/// XML is parsed in memory; larger exports are converted in parts. Also the limit for one
/// harvested OAI-PMH page.
pub const MAX_INPUT_BYTES: u64 = 64 * 1024 * 1024;
/// The record `4eve harvest` keeps in its folder.
pub const HARVEST_NAME: &str = "harvest.json";
pub const HARVEST_SCHEMA: &str = "4eve.harvest/1";
const MARC: &str = "http://www.loc.gov/MARC21/slim";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const OAI_DC: &str = "http://www.openarchives.org/OAI/2.0/oai_dc/";
const OAI: &str = "http://www.openarchives.org/OAI/2.0/";

pub struct ConvertOptions<'a> {
    /// One of [`FORMATS`].
    pub format: &'a str,
    pub input: &'a Path,
    /// The folder file references are resolved in (default: the input's folder).
    pub files: Option<&'a Path>,
    /// The rights every converted edition receives: an edition's `rights` object of `4eve.import/1`.
    pub rights: &'a Path,
    pub source_name: &'a str,
    pub source_terms: &'a str,
    pub provenance: Option<&'a str>,
    /// A new folder for the result.
    pub output: &'a Path,
}

#[derive(Debug, Clone, Serialize)]
pub struct Skipped {
    pub record: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConvertSummary {
    pub format: String,
    pub output: String,
    /// Records read from the input, including those skipped.
    pub records: u64,
    pub editions: u64,
    pub works: u64,
    pub files: u64,
    pub skipped: Vec<Skipped>,
    /// The source has more records (an OAI-PMH resumption token): harvest them and convert them too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resumption_token: Option<String>,
    pub findings: Vec<Finding>,
    pub next_step: String,
}

/// How a harvest folder's pages were obtained: one OAI-PMH `ListRecords` request and the pages
/// it returned, each with its digest, so a page changed later is noticed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Harvest {
    pub schema: String,
    /// The repository's base URL.
    pub endpoint: String,
    pub metadata_prefix: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    pub started: Timestamp,
    pub updated: Timestamp,
    /// The repository has no more pages for this request.
    pub complete: bool,
    /// Asks for the next page while the harvest is unfinished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_token: Option<String>,
    pub pages: Vec<HarvestPage>,
    /// Records in all pages, without the deleted ones.
    pub records: u64,
    pub deleted: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarvestPage {
    /// The saved response, relative to the harvest folder.
    pub file: String,
    /// The request that returned it.
    pub url: String,
    pub fetched: Timestamp,
    pub sha256: String,
    pub bytes: u64,
    pub records: u64,
    pub deleted: u64,
}

/// What one OAI-PMH response holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OaiPage {
    pub records: u64,
    pub deleted: u64,
    /// Asks for the next page; none on the last page.
    pub token: Option<String>,
    /// The protocol error the repository answered with, as code and message (`noRecordsMatch`
    /// means that nothing matched the request).
    pub error: Option<(String, String)>,
}

/// Read an OAI-PMH response without converting it.
pub fn oai_page(bytes: &[u8]) -> Result<OaiPage> {
    let text = std::str::from_utf8(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes))
        .map_err(|_| Error::new(Code::ImportInvalid, "not an OAI-PMH response (not UTF-8 text)"))?;
    let doc = xml(text)?;
    let root = doc.root_element();
    if root.tag_name().name() != "OAI-PMH" || root.tag_name().namespace() != Some(OAI) {
        return Err(Error::new(Code::ImportInvalid, "not an OAI-PMH response (expected an OAI-PMH root element)"));
    }
    let error =
        root.children().find(|c| c.is_element() && c.tag_name().name() == "error").map(|e| (e.attribute("code").unwrap_or("error").to_owned(), text_of(e)));
    let mut page = OaiPage { records: 0, deleted: 0, token: None, error };
    for record in root.descendants().filter(|n| n.is_element() && n.tag_name().name() == "record" && n.tag_name().namespace() == Some(OAI)) {
        if elements(record, "header").next().and_then(|h| h.attribute("status")) == Some("deleted") {
            page.deleted += 1;
        } else {
            page.records += 1;
        }
    }
    page.token = root.descendants().find(|n| n.is_element() && n.tag_name().name() == "resumptionToken").map(text_of).filter(|t| !t.is_empty());
    Ok(page)
}

/// A harvest folder's record, if the folder has one.
pub fn read_harvest(dir: &Path) -> Result<Option<Harvest>> {
    let path = dir.join(HARVEST_NAME);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::io(path.display(), &e)),
    };
    let harvest: Harvest = strict_json::parse_typed(&bytes, &Limits::DOCUMENT)?;
    four_eve_core::model::check_schema(&harvest.schema, HARVEST_SCHEMA)?;
    Ok(Some(harvest))
}

/// The provenance of records from a harvest: where, how and when they were obtained.
fn harvest_provenance(h: &Harvest) -> String {
    let mut request = format!("metadataPrefix {}", h.metadata_prefix);
    for (name, value) in [("set", &h.set), ("from", &h.from), ("until", &h.until)] {
        if let Some(v) = value {
            request.push_str(&format!(", {name} {v}"));
        }
    }
    format!(
        "Harvested with 4eve harvest from the OAI-PMH repository {} (ListRecords, {request}) between {} and {}: {} page(s), {} record(s), {} deleted{}.",
        h.endpoint,
        h.started.format(),
        h.updated.format(),
        h.pages.len(),
        h.records,
        h.deleted,
        if h.complete { "" } else { "; unfinished, the repository has more records" }
    )
}

/// The records of every page in a harvest folder, each page checked against the digest recorded
/// when it was saved.
fn harvested_records(dir: &Path, findings: &mut Vec<Finding>, skipped: &mut Vec<Skipped>, token: &mut Option<String>) -> Result<(Vec<Rec>, Harvest)> {
    let harvest = read_harvest(dir)?.ok_or_else(|| {
        Error::new(Code::ImportInvalid, format!("{} holds no {HARVEST_NAME}: a folder is converted only as the pages saved by 4eve harvest", dir.display()))
    })?;
    let mut out = Vec::new();
    for page in &harvest.pages {
        let rel = RelPath::parse(&page.file).map_err(|e| Error::new(Code::ImportInvalid, format!("{HARVEST_NAME}: {}: {}", page.file, e.message)))?;
        let path = rel.under(dir);
        let size = std::fs::metadata(&path).map_err(|e| Error::io(path.display(), &e))?.len();
        if size > MAX_INPUT_BYTES {
            return Err(Error::new(Code::ImportLimitExceeded, format!("{} is larger than 64 MB", page.file)));
        }
        let bytes = std::fs::read(&path).map_err(|e| Error::io(path.display(), &e))?;
        if Sha256Digest::of_bytes(&bytes).hex() != page.sha256 {
            return Err(Error::new(Code::ObjectDigestMismatch, format!("{} changed after it was harvested; harvest again", page.file)));
        }
        if oai_page(&bytes)?.error.is_some_and(|(code, _)| code == "noRecordsMatch") {
            continue;
        }
        let text = std::str::from_utf8(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).map_err(|_| Error::new(Code::ImportInvalid, "not UTF-8"))?;
        let mut page_token = None;
        out.extend(oai_records(&xml(text)?, findings, skipped, &mut page_token)?);
    }
    *token = if harvest.complete { None } else { harvest.next_token.clone() };
    Ok((out, harvest))
}

/// One source record before it becomes an edition (and its work) in the manifest.
#[derive(Debug, Default)]
struct Rec {
    /// Where it came from, for messages: `row 3`, `record fx-0001`, an OAI identifier.
    label: String,
    key: String,
    work: Option<String>,
    title: String,
    alternate_titles: Vec<(String, &'static str)>,
    language: Option<String>,
    original_language: Option<String>,
    /// Name, role and sort name.
    contributors: Vec<(String, String, Option<String>)>,
    edition_statement: Option<String>,
    publisher: Option<String>,
    place: Option<String>,
    date: Option<String>,
    identifiers: Vec<(String, String)>,
    subjects: Vec<(String, Option<String>)>,
    description: Option<String>,
    notes: Vec<String>,
    /// Replacements for the template's `basis`, `statement`, `license` or `attribution`.
    rights_text: BTreeMap<&'static str, String>,
    files: Vec<String>,
    /// Labels for `files` in the same order (IIIF canvas labels); otherwise a file is labeled
    /// with its reference.
    file_labels: Vec<String>,
    /// The institution that holds the original (a IIIF provider).
    institution: Option<String>,
}

/// Convert `opts.input` into a new import folder at `opts.output`.
pub fn convert(opts: &ConvertOptions<'_>) -> Result<ConvertSummary> {
    if !FORMATS.contains(&opts.format) {
        return Err(Error::new(Code::Usage, format!("unknown format {:?}; use {}", opts.format, FORMATS.join(", "))));
    }
    if is_occupied(opts.output) {
        return Err(Error::new(Code::DestinationExists, format!("{} is not empty; convert into a new folder", opts.output.display())));
    }
    if opts.source_name.trim().is_empty() || opts.source_terms.trim().is_empty() {
        return Err(Error::new(Code::ImportProvenanceRequired, "name the source and its terms (--source-name, --source-terms)"));
    }
    let template = rights_template(opts.rights)?;
    let mut findings = Vec::new();
    let mut skipped = Vec::new();
    let mut token = None;
    if opts.input.is_dir() {
        if opts.format != "oai-pmh" {
            return Err(Error::new(
                Code::Usage,
                format!("{} is a folder: only the pages saved by 4eve harvest are read from a folder (--from oai-pmh)", opts.input.display()),
            ));
        }
        let (records, harvest) = harvested_records(opts.input, &mut findings, &mut skipped, &mut token)?;
        let provenance = opts.provenance.map(str::to_owned).unwrap_or_else(|| harvest_provenance(&harvest));
        return finish(opts, &template, records, findings, skipped, token, &provenance);
    }
    let size = std::fs::metadata(opts.input).map_err(|e| Error::io(opts.input.display(), &e))?.len();
    if size > MAX_INPUT_BYTES {
        return Err(Error::new(Code::ImportLimitExceeded, format!("{} is larger than 64 MB; convert the export in parts", opts.input.display())));
    }
    let bytes = std::fs::read(opts.input).map_err(|e| Error::io(opts.input.display(), &e))?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| Error::new(Code::ImportInvalid, format!("{} is not UTF-8 text", opts.input.display())))?;
    let records = match opts.format {
        "csv" => csv_records(text, &mut findings)?,
        "marcxml" => {
            let doc = xml(text)?;
            doc.descendants().filter(|n| marc(n, "record")).enumerate().map(|(i, r)| marc_record(r, i + 1, &mut findings)).collect()
        }
        "dc" => {
            let doc = xml(text)?;
            dc_containers(doc.root_element())
                .into_iter()
                .enumerate()
                .map(|(i, r)| dc_record(r, &format!("record #{}", i + 1), &format!("dc-{}", i + 1)))
                .collect()
        }
        "opds" if text.trim_start().starts_with('{') => opds2_records(text, &mut skipped)?,
        "opds" => {
            let doc = xml(text)?;
            opds_records(&doc, &mut skipped)?
        }
        "iiif" => vec![iiif_record(text, opts.files, &mut findings, &mut skipped)?].into_iter().flatten().collect(),
        _ => {
            let doc = xml(text)?;
            oai_records(&doc, &mut findings, &mut skipped, &mut token)?
        }
    };
    finish(opts, &template, records, findings, skipped, token, opts.provenance.unwrap_or(""))
}

fn finish(
    opts: &ConvertOptions<'_>,
    template: &Value,
    records: Vec<Rec>,
    mut findings: Vec<Finding>,
    mut skipped: Vec<Skipped>,
    token: Option<String>,
    provenance: &str,
) -> Result<ConvertSummary> {
    let files_dir = match opts.files {
        Some(d) => d.to_path_buf(),
        // A harvest folder holds pages, not the files records refer to.
        None if opts.input.is_dir() => opts.input.join("files"),
        None => opts.input.parent().map(Path::to_path_buf).unwrap_or_default(),
    };
    let read = records.len() as u64 + skipped.len() as u64;
    let mut summary = build(opts, template, records, &files_dir, provenance, &mut findings, &mut skipped)?;
    summary.records = read;
    summary.findings = findings;
    summary.skipped = skipped;
    summary.resumption_token = token;
    Ok(summary)
}

fn rights_template(path: &Path) -> Result<Value> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path.display(), &e))?;
    let value: Value = four_eve_core::strict_json::parse_typed(&bytes, &four_eve_core::strict_json::Limits::DOCUMENT)?;
    let ok = value.is_object() && ["basis", "statement"].iter().all(|k| value[*k].as_str().is_some_and(|s| !s.trim().is_empty()));
    if !ok {
        return Err(Error::new(
            Code::ImportInvalid,
            format!("{} must be a rights object with at least basis and statement (the `rights` of an edition in 4eve.import/1)", path.display()),
        ));
    }
    Ok(value)
}

fn xml(text: &str) -> Result<roxmltree::Document<'_>> {
    // Default options refuse DTDs, so no entity expansion or external reference is possible.
    roxmltree::Document::parse(text).map_err(|e| Error::new(Code::ImportInvalid, format!("not well-formed XML, or it declares a DTD (refused): {e}")))
}

type Node<'a, 'i> = roxmltree::Node<'a, 'i>;

fn marc(n: &Node<'_, '_>, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace().is_none_or(|ns| ns == MARC)
}

fn elements<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(move |c| c.is_element() && c.tag_name().name() == name)
}

/// The text inside an element, with runs of white space collapsed.
fn text_of(n: Node<'_, '_>) -> String {
    let raw: String = n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect();
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn datafields<'a, 'i>(r: Node<'a, 'i>, tag: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    elements(r, "datafield").filter(move |f| f.attribute("tag") == Some(tag))
}

fn subfields(f: Node<'_, '_>, code: &str) -> Vec<String> {
    elements(f, "subfield").filter(|s| s.attribute("code") == Some(code)).map(text_of).filter(|t| !t.is_empty()).collect()
}

fn subfield(f: Node<'_, '_>, code: &str) -> Option<String> {
    subfields(f, code).into_iter().next()
}

/// The first value of a subfield in any field with this tag.
fn first(r: Node<'_, '_>, tag: &'static str, code: &str) -> Option<String> {
    datafields(r, tag).find_map(|f| subfield(f, code))
}

/// A heading without the ISBD punctuation that separates MARC subfields (` :`, ` /`, `,`, a final
/// period that does not end an initial).
fn isbd(s: &str) -> String {
    let mut t = s.trim();
    loop {
        let before = t;
        for p in [" /", " :", " ;", " =", ","] {
            if let Some(x) = t.strip_suffix(p) {
                t = x.trim_end();
            }
        }
        if let Some(x) = t.strip_suffix('.') {
            let last = x.rsplit([' ', ',', '.']).next().unwrap_or("");
            if !(last.chars().count() == 1 && last.chars().all(char::is_uppercase)) {
                t = x.trim_end();
            }
        }
        if t == before {
            return t.to_owned();
        }
    }
}

/// `Surname, Forename` as `Forename Surname`, keeping the inverted form to sort by.
fn person(heading: &str) -> (String, Option<String>) {
    let h = isbd(heading);
    match h.split_once(", ") {
        Some((surname, forename)) if !forename.contains(',') && !surname.is_empty() && !forename.is_empty() => (format!("{forename} {surname}"), Some(h)),
        _ => (h, None),
    }
}

/// MARC relator terms (`$e`) or codes (`$4`) as the roles readers see.
fn role(term: Option<String>, code: Option<String>, default: &str) -> String {
    if let Some(t) = term.map(|t| isbd(&t).to_lowercase()).filter(|t| !t.is_empty()) {
        return t;
    }
    match code.as_deref().map(|c| c.trim().trim_end_matches('.')) {
        Some("aut") => "author",
        Some("edt") => "editor",
        Some("trl") => "translator",
        Some("ill") => "illustrator",
        Some("com") => "compiler",
        Some(_) => "contributor",
        None => default,
    }
    .to_owned()
}

fn marc_record(r: Node<'_, '_>, n: usize, findings: &mut Vec<Finding>) -> Rec {
    let control = |tag: &str| elements(r, "controlfield").find(|c| c.attribute("tag") == Some(tag)).map(|c| c.text().unwrap_or("").to_owned());
    let id = control("001").map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
    let label = id.as_deref().map_or_else(|| format!("record #{n}"), |i| format!("record {i}"));
    let f008: Vec<char> = control("008").unwrap_or_default().chars().collect();
    let at = |from: usize, to: usize| -> Option<String> { (f008.len() >= to).then(|| f008[from..to].iter().collect()) };
    let mut rec = Rec { label: label.clone(), key: format!("marc-{}", id.unwrap_or_else(|| n.to_string())), ..Rec::default() };
    if let Some(f) = datafields(r, "245").next() {
        let a = subfield(f, "a").map(|s| isbd(&s)).unwrap_or_default();
        rec.title = match subfield(f, "b").map(|s| isbd(&s)) {
            Some(b) if !a.is_empty() => format!("{a}: {b}"),
            _ => a,
        };
    }
    for (tag, kind) in [("246", "alternative"), ("240", "uniform"), ("130", "uniform")] {
        for f in datafields(r, tag) {
            if let Some(a) = subfield(f, "a") {
                rec.alternate_titles.push((isbd(&a), kind));
            }
        }
    }
    let code = |c: String| -> Option<String> { (c.chars().count() >= 3).then(|| c.chars().take(3).collect::<String>().to_lowercase()) };
    rec.language = first(r, "041", "a").and_then(code).or_else(|| at(35, 38).filter(|l| l.trim().len() == 3 && !matches!(l.as_str(), "und" | "|||" | "zxx")));
    rec.original_language = first(r, "041", "h").and_then(code);
    for (tag, default, surname) in [
        ("100", "author", true),
        ("110", "author", false),
        ("111", "author", false),
        ("700", "contributor", true),
        ("710", "contributor", false),
        ("711", "contributor", false),
    ] {
        for f in datafields(r, tag) {
            let Some(a) = subfield(f, "a") else { continue };
            let heading = match subfield(f, "b") {
                Some(b) if !surname => format!("{} {}", isbd(&a), isbd(&b)),
                _ => a,
            };
            let (name, sort) = if surname && f.attribute("ind1") == Some("1") { person(&heading) } else { (isbd(&heading), None) };
            rec.contributors.push((name, role(subfield(f, "e"), subfield(f, "4"), default), sort));
        }
    }
    let imprint = datafields(r, "264").find(|f| f.attribute("ind2") == Some("1")).or_else(|| datafields(r, "260").next());
    if let Some(f) = imprint {
        rec.place = subfield(f, "a").map(|s| isbd(&s)).filter(|s| !s.is_empty());
        rec.publisher = subfield(f, "b").map(|s| isbd(&s)).filter(|s| !s.is_empty());
        rec.date = subfield(f, "c");
    }
    if rec.date.is_none() {
        rec.date = at(7, 11).filter(|d| d.bytes().all(|b| b.is_ascii_digit()));
    }
    rec.edition_statement = first(r, "250", "a").map(|s| isbd(&s));
    rec.description = first(r, "520", "a");
    for (tag, scheme) in [("020", "isbn"), ("022", "issn"), ("010", "lccn")] {
        for f in datafields(r, tag) {
            if let Some(v) = subfield(f, "a").and_then(|v| v.split_whitespace().next().map(|t| t.replace('-', ""))) {
                rec.identifiers.push((scheme.to_owned(), v));
            }
        }
    }
    for f in datafields(r, "024").filter(|f| f.attribute("ind1") == Some("7")) {
        if let (Some(v), Some(s)) = (subfield(f, "a"), subfield(f, "2")) {
            rec.identifiers.push((s.to_lowercase(), v));
        }
    }
    for v in datafields(r, "035").flat_map(|f| subfields(f, "a")) {
        if let Some(n) = v.strip_prefix("(OCoLC)") {
            rec.identifiers.push(("oclc".into(), n.trim_start_matches(|c: char| c.is_ascii_alphabetic()).to_owned()));
        }
    }
    for tag in ["600", "610", "611", "630", "650", "651", "655", "653"] {
        for f in datafields(r, tag) {
            // Heading and subdivisions in the record's order: "Mountains -- Romania -- Travel notes".
            let parts: Vec<String> = elements(f, "subfield")
                .filter(|s| matches!(s.attribute("code"), Some("a" | "v" | "x" | "y" | "z")))
                .map(text_of)
                .map(|t| isbd(&t))
                .filter(|t| !t.is_empty())
                .collect();
            if parts.is_empty() {
                continue;
            }
            let scheme = match (tag, f.attribute("ind2")) {
                ("653", _) => None,
                (_, Some("0")) => Some("lcsh".to_owned()),
                (_, Some("2")) => Some("mesh".to_owned()),
                (_, Some("7")) => subfield(f, "2"),
                _ => None,
            };
            rec.subjects.push((parts.join(" -- "), scheme));
        }
    }
    let rights: Vec<String> = ["506", "540"].into_iter().flat_map(|t| datafields(r, t)).filter_map(|f| subfield(f, "a")).collect();
    if !rights.is_empty() {
        rec.notes.push(format!("rights note in the source: {}", rights.join(" ")));
    }
    for u in datafields(r, "856").flat_map(|f| subfields(f, "u")) {
        if u.contains("://") {
            rec.identifiers.push(("url".into(), u));
        } else {
            rec.files.push(u);
        }
    }
    if rec.language.is_some() && first(r, "041", "a").is_none() {
        findings.push(Finding::info(Code::ImportInvalid, &label, "language taken from field 008"));
    }
    rec
}

/// Elements that hold Dublin Core elements directly: an `oai_dc:dc`, or any record wrapper.
fn dc_containers<'a, 'i>(root: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    root.descendants()
        .filter(|n| n.is_element() && n.tag_name().namespace() != Some(DC) && n.children().any(|c| c.is_element() && c.tag_name().namespace() == Some(DC)))
        .collect()
}

fn dc_record(d: Node<'_, '_>, label: &str, key: &str) -> Rec {
    let values = |name: &str| -> Vec<String> {
        d.children()
            .filter(|c| c.is_element() && c.tag_name().namespace() == Some(DC) && c.tag_name().name() == name)
            .map(text_of)
            .filter(|t| !t.is_empty())
            .collect()
    };
    let mut rec = Rec { label: label.to_owned(), key: key.to_owned(), ..Rec::default() };
    let mut titles = values("title").into_iter();
    rec.title = titles.next().unwrap_or_default();
    rec.alternate_titles = titles.map(|t| (t, "alternative")).collect();
    rec.contributors = values("creator").into_iter().map(|n| (n, "author".to_owned(), None)).collect();
    rec.contributors.extend(values("contributor").into_iter().map(|n| (n, "contributor".to_owned(), None)));
    rec.subjects = values("subject").iter().flat_map(|s| s.split(';')).map(str::trim).filter(|s| !s.is_empty()).map(|s| (s.to_owned(), None)).collect();
    rec.description = values("description").into_iter().next();
    rec.publisher = values("publisher").into_iter().next();
    rec.date = values("date").into_iter().next();
    rec.language = values("language").into_iter().next();
    for id in values("identifier") {
        rec.identifiers.push(identifier(&id));
    }
    let rights = values("rights");
    if !rights.is_empty() {
        rec.notes.push(format!("rights note in the source: {}", rights.join(" ")));
    }
    let sources = values("source");
    if !sources.is_empty() {
        rec.notes.push(format!("source: {}", sources.join("; ")));
    }
    rec
}

/// An identifier from free text: ISBN, ISSN, DOI, a web address, or kept as given.
fn identifier(text: &str) -> (String, String) {
    let t = text.trim();
    let lower = t.to_lowercase();
    for (prefix, scheme) in
        [("urn:isbn:", "isbn"), ("isbn:", "isbn"), ("isbn ", "isbn"), ("urn:issn:", "issn"), ("issn:", "issn"), ("issn ", "issn"), ("doi:", "doi")]
    {
        if lower.starts_with(prefix) {
            let value = t[prefix.len()..].trim();
            // ISBNs and ISSNs are compared without hyphens or spaces; DOIs keep theirs.
            return (scheme.into(), if scheme == "doi" { value.to_owned() } else { value.replace(['-', ' '], "") });
        }
    }
    if let Some(doi) = lower.strip_prefix("https://doi.org/").map(|_| &t["https://doi.org/".len()..]) {
        return ("doi".into(), doi.to_owned());
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return ("url".into(), t.to_owned());
    }
    ("local".into(), t.to_owned())
}

fn oai_records(doc: &roxmltree::Document<'_>, findings: &mut Vec<Finding>, skipped: &mut Vec<Skipped>, token: &mut Option<String>) -> Result<Vec<Rec>> {
    let root = doc.root_element();
    if root.tag_name().name() != "OAI-PMH" || root.tag_name().namespace() != Some(OAI) {
        return Err(Error::new(Code::ImportInvalid, "not an OAI-PMH response (expected an OAI-PMH root element)"));
    }
    if let Some(e) = root.children().find(|c| c.is_element() && c.tag_name().name() == "error") {
        let code = e.attribute("code").unwrap_or("error");
        return Err(Error::new(Code::ImportInvalid, format!("the OAI-PMH response is an error ({code}): {}", text_of(e))));
    }
    *token = root.descendants().find(|n| n.is_element() && n.tag_name().name() == "resumptionToken").map(text_of).filter(|t| !t.is_empty());
    let mut out = Vec::new();
    for (i, record) in root.descendants().filter(|n| n.is_element() && n.tag_name().name() == "record" && n.tag_name().namespace() == Some(OAI)).enumerate() {
        let header = elements(record, "header").next();
        let id = header.and_then(|h| elements(h, "identifier").next()).map(text_of).unwrap_or_else(|| format!("record #{}", i + 1));
        if header.and_then(|h| h.attribute("status")) == Some("deleted") {
            skipped.push(Skipped { record: id, reason: "deleted at the source".into() });
            continue;
        }
        let key = format!("oai-{id}");
        let Some(metadata) = elements(record, "metadata").next().and_then(|m| m.children().find(|c| c.is_element())) else {
            skipped.push(Skipped { record: id, reason: "no metadata".into() });
            continue;
        };
        match metadata.tag_name().namespace() {
            Some(OAI_DC) => out.push(dc_record(metadata, &id, &key)),
            Some(MARC) => {
                let marc_node = if metadata.tag_name().name() == "record" { Some(metadata) } else { metadata.descendants().find(|n| marc(n, "record")) };
                match marc_node {
                    Some(m) => {
                        let mut rec = marc_record(m, i + 1, findings);
                        rec.label = id;
                        rec.key = key;
                        out.push(rec);
                    }
                    None => skipped.push(Skipped { record: id, reason: "no MARC record in the metadata".into() }),
                }
            }
            other => skipped.push(Skipped { record: id, reason: format!("unsupported metadata format {}", other.unwrap_or("without a namespace")) }),
        }
    }
    Ok(out)
}

const ATOM: &[&str] = &["http://www.w3.org/2005/Atom"];
/// OPDS feeds use DCMI terms; some use the older element set.
const DC_ANY: &[&str] = &["http://purl.org/dc/terms/", DC];

fn children_in<'a, 'i>(n: Node<'a, 'i>, namespaces: &'static [&'static str], name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(move |c| c.is_element() && c.tag_name().name() == name && c.tag_name().namespace().is_some_and(|ns| namespaces.contains(&ns)))
}

const ACQUISITION: &str = "http://opds-spec.org/acquisition";

/// An OPDS acquisition link. The publication itself (`acquisition`, `acquisition/open-access`) at
/// a relative address is a file in the files folder and at an absolute one an address; a path on
/// the source's server, or a purchase, loan, subscription or sample, is only noted. Nothing is
/// downloaded.
fn acquisition(rec: &mut Rec, rel: &str, href: &str) {
    let Some(kind) = rel.strip_prefix(ACQUISITION) else { return };
    let href = href.trim();
    if href.is_empty() {
        return;
    }
    let note = if !matches!(kind, "" | "/open-access") {
        format!("offered by the source ({}) at {href}", kind.trim_start_matches('/'))
    } else if href.contains("://") {
        let url = ("url".to_owned(), href.to_owned());
        if !rec.identifiers.contains(&url) {
            rec.identifiers.push(url);
        }
        return;
    } else if href.starts_with('/') || href.contains(['?', '#']) {
        format!("acquisition link on the source's server: {href}")
    } else {
        let path = percent_decoded(href);
        if !rec.files.contains(&path) {
            rec.files.push(path);
        }
        return;
    };
    if !rec.notes.contains(&note) {
        rec.notes.push(note);
    }
}

/// A relative address as a file path: `%20` is a space. Invalid escapes are kept as written.
fn percent_decoded(href: &str) -> String {
    let b = href.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |x: u8| (x as char).to_digit(16);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| href.to_owned())
}

/// An OPDS 1 catalog feed (Atom): every entry with metadata is a publication. Entries that only
/// link to other catalog feeds (navigation) are skipped; convert those feeds instead.
fn opds_records(doc: &roxmltree::Document<'_>, skipped: &mut Vec<Skipped>) -> Result<Vec<Rec>> {
    let root = doc.root_element();
    if root.tag_name().name() != "feed" || !root.tag_name().namespace().is_some_and(|ns| ATOM.contains(&ns)) {
        return Err(Error::new(Code::ImportInvalid, "not an OPDS catalog (expected an Atom feed)"));
    }
    let mut out = Vec::new();
    for (i, entry) in children_in(root, ATOM, "entry").enumerate() {
        let values = |namespaces: &'static [&'static str], name: &'static str| -> Vec<String> {
            children_in(entry, namespaces, name).map(text_of).filter(|t| !t.is_empty()).collect()
        };
        let first = |namespaces: &'static [&'static str], name: &'static str| values(namespaces, name).into_iter().next();
        let id = first(ATOM, "id");
        let label = id.clone().unwrap_or_else(|| format!("entry #{}", i + 1));
        let links: Vec<(&str, &str, &str)> = children_in(entry, ATOM, "link")
            .filter_map(|l| Some((l.attribute("rel").unwrap_or("alternate"), l.attribute("href")?, l.attribute("type").unwrap_or(""))))
            .collect();
        let acquires = links.iter().any(|(rel, _, _)| rel.starts_with(ACQUISITION));
        // A link to another feed (not to a complete entry) makes this a navigation entry.
        if !acquires && links.iter().any(|(_, _, t)| t.contains("profile=opds-catalog") && !t.contains("type=entry")) {
            skipped.push(Skipped { record: label, reason: "a navigation entry that links to another catalog feed; convert that feed".into() });
            continue;
        }
        let mut rec = Rec {
            label,
            key: format!("opds-{}", id.clone().unwrap_or_else(|| (i + 1).to_string())),
            title: first(ATOM, "title").unwrap_or_default(),
            language: first(DC_ANY, "language"),
            date: first(DC_ANY, "issued").or_else(|| first(ATOM, "published")).or_else(|| first(DC_ANY, "date")),
            publisher: first(DC_ANY, "publisher"),
            description: first(ATOM, "summary").or_else(|| first(ATOM, "content")).map(|t| plain(&t)),
            ..Rec::default()
        };
        for (element, role) in [("author", "author"), ("contributor", "contributor")] {
            for person in children_in(entry, ATOM, element) {
                if let Some(name) = children_in(person, ATOM, "name").map(text_of).find(|t| !t.is_empty()) {
                    rec.contributors.push((name, role.to_owned(), None));
                }
            }
        }
        // An entry's urn:uuid identifies the feed entry, not the publication.
        for value in values(DC_ANY, "identifier").into_iter().chain(id.filter(|i| !i.starts_with("urn:uuid:"))) {
            let parsed = identifier(&value);
            if !rec.identifiers.contains(&parsed) {
                rec.identifiers.push(parsed);
            }
        }
        for category in children_in(entry, ATOM, "category") {
            if let Some(value) = category.attribute("label").or(category.attribute("term")).map(str::trim).filter(|v| !v.is_empty()) {
                rec.subjects.push((value.to_owned(), category.attribute("scheme").map(str::to_owned)));
            }
        }
        let rights = values(ATOM, "rights");
        if !rights.is_empty() {
            rec.notes.push(format!("rights note in the source: {}", rights.join(" ")));
        }
        for (rel, href, _) in links {
            acquisition(&mut rec, rel, href);
        }
        out.push(rec);
    }
    Ok(out)
}

/// The names (with a sort name) in an OPDS 2 contributor value: a string, an object with a
/// `name` (a string or language map) and `sortAs`, or a list of either.
fn opds2_names(v: &Value) -> Vec<(String, Option<String>)> {
    match v {
        Value::String(s) => vec![(plain(s), None)],
        Value::Array(items) => items.iter().flat_map(opds2_names).collect(),
        Value::Object(o) => {
            let sort = o.get("sortAs").and_then(Value::as_str).map(plain).filter(|s| !s.is_empty());
            localized(&o["name"]).into_iter().next().map(|(_, name)| vec![(name, sort)]).unwrap_or_default()
        }
        _ => Vec::new(),
    }
    .into_iter()
    .filter(|(n, _)| !n.is_empty())
    .collect()
}

/// OPDS 2 contributor roles (Readium Web Publication Manifest) as the roles readers see.
const OPDS2_ROLES: [(&str, &str); 10] = [
    ("author", "author"),
    ("translator", "translator"),
    ("editor", "editor"),
    ("illustrator", "illustrator"),
    ("artist", "artist"),
    ("narrator", "narrator"),
    ("colorist", "colorist"),
    ("penciler", "penciler"),
    ("inker", "inker"),
    ("contributor", "contributor"),
];

/// An OPDS 2 feed (JSON): its publications, including those in groups, or a single publication.
fn opds2_records(text: &str, skipped: &mut Vec<Skipped>) -> Result<Vec<Rec>> {
    let feed: Value = serde_json::from_str(text).map_err(|e| Error::new(Code::ImportInvalid, format!("not JSON: {e}")))?;
    let rels = |link: &Value| -> Vec<String> {
        match &link["rel"] {
            Value::String(r) => vec![r.clone()],
            Value::Array(rs) => rs.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
            _ => Vec::new(),
        }
    };
    let mut publications: Vec<&Value> = feed["publications"].as_array().into_iter().flatten().collect();
    publications.extend(feed["groups"].as_array().into_iter().flatten().flat_map(|g| g["publications"].as_array().into_iter().flatten()));
    let single = feed["links"].as_array().into_iter().flatten().any(|l| rels(l).iter().any(|r| r.starts_with(ACQUISITION)));
    if publications.is_empty() && single && feed["metadata"]["title"] != Value::Null {
        publications.push(&feed);
    }
    if publications.is_empty() {
        let navigation = feed["navigation"].as_array().is_some_and(|n| !n.is_empty());
        return Err(Error::new(
            Code::ImportInvalid,
            if navigation { "the OPDS feed only navigates to other feeds; convert those" } else { "not an OPDS 2 feed or publication (no publications)" },
        ));
    }
    let mut out = Vec::new();
    for (i, publication) in publications.into_iter().enumerate() {
        let m = &publication["metadata"];
        let id = m["identifier"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let label = id.clone().unwrap_or_else(|| format!("publication #{}", i + 1));
        if !m.is_object() {
            skipped.push(Skipped { record: label, reason: "no metadata".into() });
            continue;
        }
        let mut rec = Rec {
            label,
            key: format!("opds-{}", id.clone().unwrap_or_else(|| (i + 1).to_string())),
            language: match &m["language"] {
                Value::Array(l) => l.iter().find_map(Value::as_str).map(str::to_owned),
                other => other.as_str().map(str::to_owned),
            },
            date: m["published"].as_str().map(str::to_owned),
            publisher: opds2_names(&m["publisher"]).into_iter().next().map(|(n, _)| n),
            description: m["description"].as_str().map(plain).filter(|d| !d.is_empty()),
            ..Rec::default()
        };
        let titles = localized(&m["title"]);
        if rec.language.is_none() {
            // A title given in one language only names the publication's language.
            let languages: BTreeSet<&str> = titles.iter().filter_map(|(l, _)| l.as_deref()).collect();
            if languages.len() == 1 {
                rec.language = languages.into_iter().next().map(str::to_owned);
            }
        }
        let wanted = rec.language.as_deref().and_then(|l| language_tag(l).ok());
        let main = titles.iter().position(|(l, _)| l.as_deref().and_then(|l| language_tag(l).ok()) == wanted).unwrap_or(0);
        rec.title = titles.get(main).map(|(_, t)| t.clone()).unwrap_or_default();
        if let Some(subtitle) = localized(&m["subtitle"]).into_iter().next().map(|(_, s)| s) {
            rec.title = format!("{}: {subtitle}", rec.title);
        }
        rec.alternate_titles = titles.iter().enumerate().filter(|(i, _)| *i != main).map(|(_, (_, t))| (t.clone(), "alternative")).collect();
        for (field, role) in OPDS2_ROLES {
            rec.contributors.extend(opds2_names(&m[field]).into_iter().map(|(name, sort)| (name, role.to_owned(), sort)));
        }
        if let Some(id) = &id {
            rec.identifiers.push(identifier(id));
        }
        let subjects = match &m["subject"] {
            Value::Array(items) => items.iter().collect(),
            Value::Null => Vec::new(),
            other => vec![other],
        };
        for subject in subjects {
            let scheme = subject["scheme"].as_str().map(str::to_owned);
            let name = subject.as_str().map(plain).or_else(|| localized(&subject["name"]).into_iter().next().map(|(_, n)| n));
            if let Some(name) = name.filter(|n| !n.is_empty()) {
                rec.subjects.push((name, scheme));
            }
        }
        for link in publication["links"].as_array().into_iter().flatten() {
            let Some(href) = link["href"].as_str() else { continue };
            for rel in rels(link) {
                acquisition(&mut rec, &rel, href);
            }
        }
        out.push(rec);
    }
    Ok(out)
}

/// The (language, text) pairs of a text property: a language map (IIIF Presentation 3 and OPDS 2),
/// or a string, `@value` object or list of either (IIIF Presentation 2). Markup is removed.
fn localized(v: &Value) -> Vec<(Option<String>, String)> {
    let pairs: Vec<(Option<String>, String)> = match v {
        Value::String(s) => vec![(None, s.clone())],
        Value::Array(items) => items.iter().flat_map(localized).collect(),
        Value::Object(map) if map.contains_key("@value") => {
            vec![(map.get("@language").and_then(Value::as_str).map(str::to_owned), map["@value"].as_str().unwrap_or("").to_owned())]
        }
        Value::Object(map) => map.iter().flat_map(|(lang, values)| localized(values).into_iter().map(move |(_, t)| (Some(lang.clone()), t))).collect(),
        _ => Vec::new(),
    };
    pairs.into_iter().map(|(l, t)| (l.filter(|l| l != "none"), plain(&t))).filter(|(_, t)| !t.is_empty()).collect()
}

fn iiif_text(v: &Value) -> Vec<String> {
    localized(v).into_iter().map(|(_, t)| t).collect()
}

/// Text from a value that may be HTML (IIIF marks HTML by a leading `<` and trailing `>`; feeds
/// often close tags): tags are removed, block elements separate words and character references
/// are decoded. White space is collapsed either way.
fn plain(text: &str) -> String {
    let t = text.trim();
    if !(t.starts_with('<') && t.ends_with('>') || t.contains("</")) {
        return t.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    const BLOCKS: [&str; 15] = ["p", "br", "div", "li", "ul", "ol", "h1", "h2", "h3", "h4", "h5", "h6", "tr", "td", "blockquote"];
    let mut out = String::new();
    let mut tag: Option<String> = None;
    for c in t.chars() {
        match (&mut tag, c) {
            (None, '<') => tag = Some(String::new()),
            (Some(name), '>') => {
                let name: String = name.trim_start_matches('/').chars().take_while(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
                if BLOCKS.contains(&name.as_str()) {
                    out.push(' ');
                }
                tag = None;
            }
            (Some(name), c) => name.push(c),
            (None, c) => out.push(c),
        }
    }
    decode_entities(&out).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`, `&nbsp;` and numeric character references.
fn decode_entities(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let decoded = rest.find(';').filter(|&e| e <= 10).and_then(|e| {
            let name = &rest[1..e];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => match name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => name.strip_prefix('#').and_then(|d| d.parse().ok()),
                }
                .and_then(char::from_u32)
                .filter(|c| !c.is_control() || c.is_whitespace()),
            };
            c.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// File names in natural order: runs of digits compare as numbers, so page-2 precedes page-10.
fn natural_key(name: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();
    for c in name.chars().chain(std::iter::once('\u{0}')) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out.push_str(&format!("{digits:0>20}"));
            digits.clear();
        }
        if c != '\u{0}' {
            out.push(c);
        }
    }
    out
}

/// A IIIF Presentation 2 or 3 manifest: one digitized object. Its images are remote and never
/// downloaded; with `--files`, the PNG and JPEG files of that folder in natural name order are its
/// pages, one per canvas, labeled like the canvases.
fn iiif_record(text: &str, files: Option<&Path>, findings: &mut Vec<Finding>, skipped: &mut Vec<Skipped>) -> Result<Option<Rec>> {
    let m: Value = serde_json::from_str(text).map_err(|e| Error::new(Code::ImportInvalid, format!("not JSON: {e}")))?;
    let kind = m["type"].as_str().or(m["@type"].as_str()).unwrap_or("");
    if kind.ends_with("Collection") {
        return Err(Error::new(Code::ImportInvalid, "a IIIF collection only lists manifests; convert each manifest"));
    }
    if kind != "Manifest" && kind != "sc:Manifest" {
        return Err(Error::new(Code::ImportInvalid, "not a IIIF Presentation manifest (type Manifest or sc:Manifest)"));
    }
    let id = m["id"].as_str().or(m["@id"].as_str()).unwrap_or("").trim().to_owned();
    let label = if id.is_empty() { "the manifest".to_owned() } else { id.clone() };
    let mut rec = Rec { label: label.clone(), key: format!("iiif-{}", if id.is_empty() { "manifest" } else { &id }), ..Rec::default() };
    for pair in m["metadata"].as_array().into_iter().flatten() {
        let name = iiif_text(&pair["label"]).into_iter().next().unwrap_or_default().to_lowercase();
        let values = iiif_text(&pair["value"]);
        let first = values.first().cloned();
        match name.as_str() {
            "author" | "authors" | "creator" | "creators" => rec.contributors.extend(values.iter().map(|v| (v.clone(), "author".to_owned(), None))),
            "contributor" | "contributors" => rec.contributors.extend(values.iter().map(|v| (v.clone(), "contributor".to_owned(), None))),
            "date" | "dates" | "date created" | "date issued" | "issued" | "created" => rec.date = rec.date.take().or(first),
            "language" | "languages" => rec.language = rec.language.take().or(first),
            "publisher" => rec.publisher = rec.publisher.take().or(first),
            "place" | "place of publication" => rec.place = rec.place.take().or(first),
            "subject" | "subjects" | "topic" | "topics" => {
                rec.subjects.extend(values.iter().flat_map(|v| v.split(';')).map(str::trim).filter(|s| !s.is_empty()).map(|s| (s.to_owned(), None)))
            }
            "identifier" | "isbn" | "shelfmark" | "call number" => rec.identifiers.extend(values.iter().map(|v| identifier(v))),
            "description" => rec.description = rec.description.take().or(first),
            _ => {}
        }
    }
    let labels = localized(&m["label"]);
    if rec.language.as_deref().is_none_or(|l| language_tag(l).is_err()) {
        // A label given in one language only names the object's language.
        let languages: BTreeSet<&str> = labels.iter().filter_map(|(l, _)| l.as_deref()).collect();
        if languages.len() == 1 {
            if let Some(named) = &rec.language {
                findings.push(Finding::info(
                    Code::ImportInvalid,
                    &label,
                    format!("the language {named:?} is not a language code; the label's language is used"),
                ));
            }
            rec.language = languages.into_iter().next().map(str::to_owned);
        }
    }
    let wanted = rec.language.as_deref().and_then(|l| language_tag(l).ok());
    let main = labels
        .iter()
        .position(|(l, _)| l.is_some() && l.as_deref().and_then(|l| language_tag(l).ok()) == wanted)
        .or_else(|| labels.iter().position(|(l, _)| l.is_none()))
        .unwrap_or(0);
    rec.title = labels.get(main).map(|(_, t)| t.clone()).unwrap_or_default();
    rec.alternate_titles = labels.iter().enumerate().filter(|(i, _)| *i != main).map(|(_, (_, t))| (t.clone(), "alternative")).collect();
    if rec.description.is_none() {
        rec.description = iiif_text(&m["summary"]).into_iter().chain(iiif_text(&m["description"])).next();
    }
    if rec.date.is_none() {
        rec.date = m["navDate"].as_str().map(str::to_owned);
    }
    let mut rights = Vec::new();
    if let Some(r) = m["rights"].as_str().or(m["license"].as_str()) {
        rights.push(r.to_owned());
    }
    rights.extend(iiif_text(&m["requiredStatement"]["value"]).into_iter().chain(iiif_text(&m["attribution"])));
    if !rights.is_empty() {
        rec.notes.push(format!("rights note in the source: {}", rights.join("; ")));
    }
    rec.institution = m["provider"].as_array().into_iter().flatten().flat_map(|p| iiif_text(&p["label"])).next();
    if !id.is_empty() {
        rec.identifiers.push(("iiif-manifest".into(), id.clone()));
    }
    for page in m["homepage"].as_array().into_iter().flatten().filter_map(|h| h["id"].as_str()).filter(|u| u.contains("://")) {
        rec.identifiers.push(("url".into(), page.to_owned()));
    }
    let canvas_label = |c: &Value| iiif_text(&c["label"]).into_iter().next().unwrap_or_default();
    let canvases: Vec<String> = match m["items"].as_array() {
        Some(items) => items.iter().filter(|c| c["type"] == "Canvas").map(canvas_label).collect(),
        None => m["sequences"][0]["canvases"].as_array().into_iter().flatten().map(canvas_label).collect(),
    };
    let Some(dir) = files else {
        findings.push(Finding::info(
            Code::ImportInvalid,
            &label,
            format!("{} canvas(es) described; their images are not included (give --files with one image per canvas, in page order)", canvases.len()),
        ));
        return Ok(Some(rec));
    };
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| Error::io(dir.display(), &e))?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && !n.eq_ignore_ascii_case("thumbs.db") && !n.eq_ignore_ascii_case("desktop.ini"))
        .collect();
    names.sort_by_key(|n| natural_key(n));
    let mut pages = Vec::new();
    let mut other = Vec::new();
    for name in names {
        // The import accepts PNG and JPEG images; TIFF or JPEG 2000 masters are converted first.
        match detect_media_type(&dir.join(&name))?.as_str() {
            "image/png" | "image/jpeg" => pages.push(name),
            _ => other.push(name),
        }
    }
    if !other.is_empty() {
        findings.push(Finding::info(Code::ImportInvalid, &label, format!("not PNG or JPEG images, so not pages: {}", other.join(", "))));
    }
    if pages.len() != canvases.len() {
        let reason = format!("{} holds {} PNG or JPEG images for {} canvases", dir.display(), pages.len(), canvases.len());
        skipped.push(Skipped { record: label, reason });
        return Ok(None);
    }
    rec.files = pages;
    rec.file_labels = canvases;
    Ok(Some(rec))
}
/// Spreadsheet columns, by their header (case-insensitive; spaces and hyphens count as `_`).
const CSV_COLUMNS: [&str; 27] = [
    "key",
    "work",
    "title",
    "alternate_titles",
    "language",
    "original_language",
    "author",
    "editor",
    "translator",
    "illustrator",
    "compiler",
    "contributor",
    "edition",
    "publisher",
    "place",
    "date",
    "subjects",
    "isbn",
    "issn",
    "doi",
    "description",
    "notes",
    "files",
    "rights_basis",
    "rights_statement",
    "license",
    "attribution",
];

fn csv_records(text: &str, findings: &mut Vec<Finding>) -> Result<Vec<Rec>> {
    let header_line = text.lines().next().unwrap_or("");
    let delimiter = if header_line.contains('\t') && !header_line.contains(',') { b'\t' } else { b',' };
    let mut reader = csv::ReaderBuilder::new().delimiter(delimiter).from_reader(text.as_bytes());
    let csv_error = |e: csv::Error| Error::new(Code::ImportInvalid, format!("CSV: {e}"));
    let headers: Vec<String> = reader.headers().map_err(csv_error)?.iter().map(|h| h.trim().to_lowercase().replace([' ', '-'], "_")).collect();
    for required in ["title", "language"] {
        if !headers.iter().any(|h| h == required) {
            return Err(Error::new(Code::ImportInvalid, format!("the CSV header has no {required} column")));
        }
    }
    let unknown: Vec<&String> = headers.iter().filter(|h| !CSV_COLUMNS.contains(&h.as_str())).collect();
    if !unknown.is_empty() {
        findings.push(Finding::warning(
            Code::ImportInvalid,
            "header",
            format!("columns ignored: {}", unknown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")),
        ));
    }
    let mut out = Vec::new();
    for (i, row) in reader.records().enumerate() {
        let row = row.map_err(csv_error)?;
        let line = row.position().map_or(i as u64 + 2, |p| p.line());
        let get = |name: &str| headers.iter().position(|h| h == name).and_then(|p| row.get(p)).map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
        let many = |name: &str| -> Vec<String> {
            get(name).map(|v| v.split(';').map(str::trim).filter(|x| !x.is_empty()).map(str::to_owned).collect()).unwrap_or_default()
        };
        let mut rec = Rec {
            label: format!("row {line}"),
            key: get("key").unwrap_or_else(|| format!("row-{line}")),
            work: get("work"),
            title: get("title").unwrap_or_default(),
            alternate_titles: many("alternate_titles").into_iter().map(|t| (t, "alternative")).collect(),
            language: get("language"),
            original_language: get("original_language"),
            edition_statement: get("edition"),
            publisher: get("publisher"),
            place: get("place"),
            date: get("date"),
            subjects: many("subjects").into_iter().map(|s| (s, None)).collect(),
            description: get("description"),
            notes: get("notes").into_iter().collect(),
            files: many("files"),
            ..Rec::default()
        };
        for role in ["author", "editor", "translator", "illustrator", "compiler", "contributor"] {
            rec.contributors.extend(many(role).into_iter().map(|n| (n, role.to_owned(), None)));
        }
        for scheme in ["isbn", "issn", "doi"] {
            rec.identifiers.extend(many(scheme).into_iter().map(|v| (scheme.to_owned(), if scheme == "doi" { v } else { v.replace(['-', ' '], "") })));
        }
        for (column, field) in [("rights_basis", "basis"), ("rights_statement", "statement"), ("license", "license"), ("attribution", "attribution")] {
            if let Some(v) = get(column) {
                rec.rights_text.insert(field, v);
            }
        }
        out.push(rec);
    }
    Ok(out)
}

/// ISO 639-1 codes with their ISO 639-2 terminology and bibliographic codes (MARC uses the latter).
const LANGUAGES: &[(&str, &str, &str)] = &[
    ("aa", "aar", ""),
    ("ab", "abk", ""),
    ("ae", "ave", ""),
    ("af", "afr", ""),
    ("ak", "aka", ""),
    ("am", "amh", ""),
    ("an", "arg", ""),
    ("ar", "ara", ""),
    ("as", "asm", ""),
    ("av", "ava", ""),
    ("ay", "aym", ""),
    ("az", "aze", ""),
    ("ba", "bak", ""),
    ("be", "bel", ""),
    ("bg", "bul", ""),
    ("bi", "bis", ""),
    ("bm", "bam", ""),
    ("bn", "ben", ""),
    ("bo", "bod", "tib"),
    ("br", "bre", ""),
    ("bs", "bos", ""),
    ("ca", "cat", ""),
    ("ce", "che", ""),
    ("ch", "cha", ""),
    ("co", "cos", ""),
    ("cr", "cre", ""),
    ("cs", "ces", "cze"),
    ("cu", "chu", ""),
    ("cv", "chv", ""),
    ("cy", "cym", "wel"),
    ("da", "dan", ""),
    ("de", "deu", "ger"),
    ("dv", "div", ""),
    ("dz", "dzo", ""),
    ("ee", "ewe", ""),
    ("el", "ell", "gre"),
    ("en", "eng", ""),
    ("eo", "epo", ""),
    ("es", "spa", ""),
    ("et", "est", ""),
    ("eu", "eus", "baq"),
    ("fa", "fas", "per"),
    ("ff", "ful", ""),
    ("fi", "fin", ""),
    ("fj", "fij", ""),
    ("fo", "fao", ""),
    ("fr", "fra", "fre"),
    ("fy", "fry", ""),
    ("ga", "gle", ""),
    ("gd", "gla", ""),
    ("gl", "glg", ""),
    ("gn", "grn", ""),
    ("gu", "guj", ""),
    ("gv", "glv", ""),
    ("ha", "hau", ""),
    ("he", "heb", ""),
    ("hi", "hin", ""),
    ("ho", "hmo", ""),
    ("hr", "hrv", "scr"),
    ("ht", "hat", ""),
    ("hu", "hun", ""),
    ("hy", "hye", "arm"),
    ("hz", "her", ""),
    ("ia", "ina", ""),
    ("id", "ind", ""),
    ("ie", "ile", ""),
    ("ig", "ibo", ""),
    ("ii", "iii", ""),
    ("ik", "ipk", ""),
    ("io", "ido", ""),
    ("is", "isl", "ice"),
    ("it", "ita", ""),
    ("iu", "iku", ""),
    ("ja", "jpn", ""),
    ("jv", "jav", ""),
    ("ka", "kat", "geo"),
    ("kg", "kon", ""),
    ("ki", "kik", ""),
    ("kj", "kua", ""),
    ("kk", "kaz", ""),
    ("kl", "kal", ""),
    ("km", "khm", ""),
    ("kn", "kan", ""),
    ("ko", "kor", ""),
    ("kr", "kau", ""),
    ("ks", "kas", ""),
    ("ku", "kur", ""),
    ("kv", "kom", ""),
    ("kw", "cor", ""),
    ("ky", "kir", ""),
    ("la", "lat", ""),
    ("lb", "ltz", ""),
    ("lg", "lug", ""),
    ("li", "lim", ""),
    ("ln", "lin", ""),
    ("lo", "lao", ""),
    ("lt", "lit", ""),
    ("lu", "lub", ""),
    ("lv", "lav", ""),
    ("mg", "mlg", ""),
    ("mh", "mah", ""),
    ("mi", "mri", "mao"),
    ("mk", "mkd", "mac"),
    ("ml", "mal", ""),
    ("mn", "mon", ""),
    ("mr", "mar", ""),
    ("ms", "msa", "may"),
    ("mt", "mlt", ""),
    ("my", "mya", "bur"),
    ("na", "nau", ""),
    ("nb", "nob", ""),
    ("nd", "nde", ""),
    ("ne", "nep", ""),
    ("ng", "ndo", ""),
    ("nl", "nld", "dut"),
    ("nn", "nno", ""),
    ("no", "nor", ""),
    ("nr", "nbl", ""),
    ("nv", "nav", ""),
    ("ny", "nya", ""),
    ("oc", "oci", ""),
    ("oj", "oji", ""),
    ("om", "orm", ""),
    ("or", "ori", ""),
    ("os", "oss", ""),
    ("pa", "pan", ""),
    ("pi", "pli", ""),
    ("pl", "pol", ""),
    ("ps", "pus", ""),
    ("pt", "por", ""),
    ("qu", "que", ""),
    ("rm", "roh", ""),
    ("rn", "run", ""),
    ("ro", "ron", "rum"),
    ("ru", "rus", ""),
    ("rw", "kin", ""),
    ("sa", "san", ""),
    ("sc", "srd", ""),
    ("sd", "snd", ""),
    ("se", "sme", ""),
    ("sg", "sag", ""),
    ("si", "sin", ""),
    ("sk", "slk", "slo"),
    ("sl", "slv", ""),
    ("sm", "smo", ""),
    ("sn", "sna", ""),
    ("so", "som", ""),
    ("sq", "sqi", "alb"),
    ("sr", "srp", "scc"),
    ("ss", "ssw", ""),
    ("st", "sot", ""),
    ("su", "sun", ""),
    ("sv", "swe", ""),
    ("sw", "swa", ""),
    ("ta", "tam", ""),
    ("te", "tel", ""),
    ("tg", "tgk", ""),
    ("th", "tha", ""),
    ("ti", "tir", ""),
    ("tk", "tuk", ""),
    ("tl", "tgl", ""),
    ("tn", "tsn", ""),
    ("to", "ton", ""),
    ("tr", "tur", ""),
    ("ts", "tso", ""),
    ("tt", "tat", ""),
    ("tw", "twi", ""),
    ("ty", "tah", ""),
    ("ug", "uig", ""),
    ("uk", "ukr", ""),
    ("ur", "urd", ""),
    ("uz", "uzb", ""),
    ("ve", "ven", ""),
    ("vi", "vie", ""),
    ("vo", "vol", ""),
    ("wa", "wln", ""),
    ("wo", "wol", ""),
    ("xh", "xho", ""),
    ("yi", "yid", ""),
    ("yo", "yor", ""),
    ("za", "zha", ""),
    ("zh", "zho", "chi"),
    ("zu", "zul", ""),
];

/// Language names that Dublin Core and IIIF records give instead of codes, in English and in a
/// few languages' own words, with the tag each stands for.
const LANGUAGE_NAMES: &[(&str, &str)] = &[
    ("afrikaans", "af"),
    ("albanian", "sq"),
    ("ancient greek", "grc"),
    ("arabic", "ar"),
    ("aramaic", "arc"),
    ("armenian", "hy"),
    ("basque", "eu"),
    ("belarusian", "be"),
    ("bengali", "bn"),
    ("bosnian", "bs"),
    ("breton", "br"),
    ("bulgarian", "bg"),
    ("catalan", "ca"),
    ("chinese", "zh"),
    ("church slavonic", "cu"),
    ("coptic", "cop"),
    ("croatian", "hr"),
    ("czech", "cs"),
    ("danish", "da"),
    ("dutch", "nl"),
    ("english", "en"),
    ("esperanto", "eo"),
    ("estonian", "et"),
    ("finnish", "fi"),
    ("french", "fr"),
    ("galician", "gl"),
    ("georgian", "ka"),
    ("german", "de"),
    ("greek", "el"),
    ("hawaiian", "haw"),
    ("hebrew", "he"),
    ("hindi", "hi"),
    ("hungarian", "hu"),
    ("icelandic", "is"),
    ("indonesian", "id"),
    ("irish", "ga"),
    ("italian", "it"),
    ("japanese", "ja"),
    ("korean", "ko"),
    ("latin", "la"),
    ("latvian", "lv"),
    ("lithuanian", "lt"),
    ("macedonian", "mk"),
    ("maltese", "mt"),
    ("middle english", "enm"),
    ("modern greek", "el"),
    ("norwegian", "no"),
    ("old english", "ang"),
    ("old french", "fro"),
    ("old norse", "non"),
    ("persian", "fa"),
    ("polish", "pl"),
    ("portuguese", "pt"),
    ("romanian", "ro"),
    ("russian", "ru"),
    ("sanskrit", "sa"),
    ("scottish gaelic", "gd"),
    ("serbian", "sr"),
    ("slovak", "sk"),
    ("slovenian", "sl"),
    ("spanish", "es"),
    ("swahili", "sw"),
    ("swedish", "sv"),
    ("syriac", "syr"),
    ("tamil", "ta"),
    ("thai", "th"),
    ("turkish", "tr"),
    ("ukrainian", "uk"),
    ("urdu", "ur"),
    ("vietnamese", "vi"),
    ("welsh", "cy"),
    ("yiddish", "yi"),
    ("čeština", "cs"),
    ("dansk", "da"),
    ("deutsch", "de"),
    ("español", "es"),
    ("français", "fr"),
    ("italiano", "it"),
    ("latina", "la"),
    ("magyar", "hu"),
    ("nederlands", "nl"),
    ("polski", "pl"),
    ("português", "pt"),
    ("română", "ro"),
    ("suomi", "fi"),
    ("svenska", "sv"),
    ("türkçe", "tr"),
    ("ελληνικά", "el"),
    ("русский", "ru"),
    ("українська", "uk"),
];

/// A language from a record as a BCP 47 tag: ISO 639-2 codes (MARC uses the bibliographic ones)
/// become their two-letter equivalent, names in [`LANGUAGE_NAMES`] their tag; other tags pass if
/// well formed with a two- or three-letter language (longer ones are reserved and unused, so such
/// a word is a name).
fn language_tag(raw: &str) -> std::result::Result<String, String> {
    let code = raw.trim().replace('_', "-");
    let lower = code.to_lowercase();
    if lower == "mol" {
        return Ok("ro".into());
    }
    if let Some((two, _, _)) = LANGUAGES.iter().find(|(_, t, b)| *t == lower || (!b.is_empty() && *b == lower)) {
        return Ok((*two).into());
    }
    if let Some((_, tag)) = LANGUAGE_NAMES.iter().find(|(name, _)| *name == lower) {
        return Ok((*tag).into());
    }
    let primary = lower.split('-').next().unwrap_or("");
    match validate_language_tag(&code) {
        Ok(()) if (2..=3).contains(&primary.len()) => Ok(code),
        _ => Err(raw.trim().to_owned()),
    }
}

/// A free-text date as a 4eve partial date: ISO forms keep their precision; otherwise the first
/// plausible year, marked approximate when the text says so (`ca.`, `circa`, `c. `, `?`).
fn partial_date(raw: &str) -> Option<Value> {
    let t = raw.trim();
    let lower = t.to_lowercase();
    let approximate = lower.contains("ca.") || lower.contains("circa") || lower.contains("c. ") || lower.contains('?') || lower.starts_with("approx");
    let date = |value: &str, precision: &str| Some(json!({"value": value, "precision": precision, "approximate": approximate}));
    let cleaned = t.trim_matches(|c: char| matches!(c, '[' | ']' | '.' | ' '));
    // Byte checks only: every byte compared is ASCII, so the slices below fall on character boundaries.
    let c = cleaned.as_bytes();
    let digits_at = |from: usize, to: usize| c.len() >= to && c[from..to].iter().all(u8::is_ascii_digit);
    if digits_at(0, 4) && c.get(4) == Some(&b'-') && digits_at(5, 7) && c.get(7) == Some(&b'-') && digits_at(8, 10) {
        return date(&cleaned[..10], "day");
    }
    if c.len() == 7 && digits_at(0, 4) && c[4] == b'-' && digits_at(5, 7) {
        return date(cleaned, "month");
    }
    let bytes = t.as_bytes();
    (0..bytes.len().saturating_sub(3))
        .find(|&i| {
            bytes[i..i + 4].iter().all(u8::is_ascii_digit)
                && (i == 0 || !bytes[i - 1].is_ascii_digit())
                && (i + 4 == bytes.len() || !bytes[i + 4].is_ascii_digit())
                && matches!(bytes[i], b'1' | b'2')
        })
        .and_then(|i| date(&t[i..i + 4], "year"))
}

/// Letters, digits, `.`, `_` and `-` only: a key that survives every file system and URL. Other
/// characters, and runs of them, become one `-`.
fn clean_key(raw: &str) -> String {
    let mut k = String::new();
    for c in raw.trim().chars() {
        let c = if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c.to_ascii_lowercase() } else { '-' };
        if !(c == '-' && k.ends_with('-')) {
            k.push(c);
        }
    }
    k.trim_matches('-').chars().take(120).collect()
}

fn build(
    opts: &ConvertOptions<'_>,
    template: &Value,
    records: Vec<Rec>,
    files_dir: &Path,
    provenance: &str,
    findings: &mut Vec<Finding>,
    skipped: &mut Vec<Skipped>,
) -> Result<ConvertSummary> {
    let input_name = opts.input.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut works: BTreeMap<String, (Value, Option<String>)> = BTreeMap::new();
    let mut editions = Vec::new();
    let mut keys = BTreeSet::new();
    let mut copies: Vec<(PathBuf, RelPath)> = Vec::new();
    let mut copied = BTreeSet::new();
    for rec in records {
        let skip = |skipped: &mut Vec<Skipped>, reason: String| skipped.push(Skipped { record: rec.label.clone(), reason });
        if rec.title.trim().is_empty() {
            skip(skipped, "no title".into());
            continue;
        }
        let language = match rec.language.as_deref().map(language_tag) {
            Some(Ok(l)) => l,
            Some(Err(raw)) => {
                skip(skipped, format!("{raw:?} is not a language code"));
                continue;
            }
            None => {
                skip(skipped, "no language".into());
                continue;
            }
        };
        let key = clean_key(&rec.key);
        if key.is_empty() || !keys.insert(key.clone()) {
            skip(skipped, format!("the key {:?} is empty or used by another record", rec.key));
            continue;
        }
        let mut files = Vec::new();
        let mut missing = None;
        for (i, reference) in rec.files.iter().enumerate() {
            let rel = match RelPath::parse(reference) {
                Ok(r) => r,
                Err(e) => {
                    missing = Some(format!("{reference}: {}", e.message));
                    break;
                }
            };
            let source = rel.under(files_dir);
            if !source.is_file() {
                missing = Some(format!("{reference} is not a file in {}", files_dir.display()));
                break;
            }
            let media_type = detect_media_type(&source)?;
            let text_access = if media_type.starts_with("text/") {
                Some("text")
            } else if media_type.starts_with("image/") {
                Some("image-only")
            } else {
                None
            };
            let path = format!("files/{}", rel.as_str());
            let label = rec.file_labels.get(i).filter(|l| !l.is_empty()).unwrap_or(reference);
            let mut file = json!({"path": path, "media_type": media_type, "role": "original", "label": label});
            if let Some(t) = text_access {
                file["text_access"] = json!(t);
            }
            files.push(file);
            if copied.insert(rel.as_str().to_owned()) {
                copies.push((source, rel));
            }
        }
        if let Some(reason) = missing {
            skip(skipped, reason);
            continue;
        }
        let date = match rec.date.as_deref() {
            Some(raw) => partial_date(raw).unwrap_or_else(|| {
                findings.push(Finding::info(Code::ImportInvalid, &rec.label, format!("the date {raw:?} has no recognizable year; recorded as unknown")));
                json!({"precision": "unknown"})
            }),
            None => json!({"precision": "unknown"}),
        };
        let original_language = rec.original_language.as_deref().and_then(|raw| match language_tag(raw) {
            Ok(l) => Some(l),
            Err(raw) => {
                findings.push(Finding::info(Code::ImportInvalid, &rec.label, format!("original language {raw:?} is not a language code; left out")));
                None
            }
        });
        let work_key = clean_key(&rec.work.clone().unwrap_or_else(|| format!("{key}-work")));
        let authors: Vec<Value> =
            rec.contributors.iter().filter(|(_, role, _)| role == "author").map(|(name, role, sort)| contributor(name, role, sort.as_deref())).collect();
        let title = json!([{"value": rec.title, "lang": language}]);
        match works.get_mut(&work_key) {
            // A work's title is the one in its original language when a record carries it.
            Some((work, Some(ol))) if *ol == language && work["titles"][0]["lang"] != json!(language) => work["titles"] = title,
            Some(_) => {}
            None => {
                let mut work = json!({"key": work_key, "titles": title, "contributors": authors});
                if let Some(ol) = &original_language {
                    work["original_language"] = json!(ol);
                }
                works.insert(work_key.clone(), (work, original_language.clone()));
            }
        }
        let mut rights = template.clone();
        for (field, value) in &rec.rights_text {
            rights[*field] = json!(value);
        }
        let mut provenance = format!("Converted by 4eve convert from {} {} of {input_name}.", opts.format, rec.label);
        for note in &rec.notes {
            let mut chars = note.trim_end_matches('.').chars();
            let sentence: String = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default();
            provenance.push_str(&format!(" {sentence}."));
        }
        let mut edition = json!({
            "key": key,
            "work": work_key,
            "title": rec.title,
            "language": language,
            "date": date,
            "contributors": rec.contributors.iter().map(|(n, r, s)| contributor(n, r, s.as_deref())).collect::<Vec<_>>(),
            "identifiers": rec.identifiers.iter().map(|(s, v)| json!({"scheme": s, "value": v})).collect::<Vec<_>>(),
            "subjects": rec.subjects.iter().map(|(v, s)| match s { Some(s) => json!({"value": v, "scheme": s}), None => json!({"value": v}) }).collect::<Vec<_>>(),
            "alternate_titles": rec.alternate_titles.iter().map(|(v, k)| json!({"value": v, "kind": k})).collect::<Vec<_>>(),
            "provenance": provenance,
            "files": files,
            "rights": rights,
        });
        for (field, value) in [
            ("edition_statement", &rec.edition_statement),
            ("publisher", &rec.publisher),
            ("place", &rec.place),
            ("description", &rec.description),
            ("source_institution", &rec.institution),
        ] {
            if let Some(v) = value {
                edition[field] = json!(v);
            }
        }
        editions.push(edition);
    }
    if editions.is_empty() {
        let reasons: Vec<String> = skipped.iter().take(5).map(|s| format!("{}: {}", s.record, s.reason)).collect();
        return Err(Error::new(Code::ImportInvalid, format!("no record could be converted ({})", reasons.join("; "))));
    }
    let mut source = json!({"name": opts.source_name.trim(), "terms": opts.source_terms.trim()});
    if !provenance.trim().is_empty() {
        source["provenance"] = json!(provenance.trim());
    }
    let manifest = json!({
        "schema": IMPORT_SCHEMA,
        "source": source,
        "works": works.values().map(|(w, _)| w.clone()).collect::<Vec<_>>(),
        "editions": editions,
    });
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    if bytes.len() > four_eve_core::strict_json::Limits::DOCUMENT.max_bytes {
        return Err(Error::new(Code::ImportLimitExceeded, "the converted manifest would exceed 16 MB; convert the export in parts"));
    }
    check_manifest(&bytes)?;
    std::fs::create_dir_all(opts.output).map_err(|e| Error::io(opts.output.display(), &e))?;
    for (source, rel) in &copies {
        let target = rel.under(&opts.output.join("files"));
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent.display(), &e))?;
        }
        let (digest, len) = hash_file(source).map_err(|e| Error::io(source.display(), &e))?;
        copy_verified(source, &target, &digest, len)?;
    }
    write_new(&opts.output.join(MANIFEST_NAME), &bytes)?;
    Ok(ConvertSummary {
        format: opts.format.to_owned(),
        output: opts.output.display().to_string(),
        records: 0,
        editions: editions.len() as u64,
        works: works.len() as u64,
        files: copies.len() as u64,
        skipped: Vec::new(),
        resumption_token: None,
        findings: Vec::new(),
        next_step: format!(
            "Read {} (every edition carries the rights template), then stage it: 4eve import {} --collection <c> --stage --as <you>",
            opts.output.join(MANIFEST_NAME).display(),
            opts.output.display()
        ),
    })
}

fn contributor(name: &str, role: &str, sort: Option<&str>) -> Value {
    let mut c = json!({"name": name, "role": role});
    if let Some(s) = sort {
        c["sort_name"] = json!(s);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marc_headings_lose_their_isbd_punctuation_but_not_their_initials() {
        assert_eq!(isbd("Drumuri de munte :"), "Drumuri de munte");
        assert_eq!(isbd("însemnări de călătorie /"), "însemnări de călătorie");
        assert_eq!(isbd("The lighthouse keeper's ledger."), "The lighthouse keeper's ledger");
        assert_eq!(isbd("Popescu, Elena,"), "Popescu, Elena");
        assert_eq!(isbd("Tolkien, J. R. R."), "Tolkien, J. R. R.");
        assert_eq!(person("Whitlow, Margaret."), ("Margaret Whitlow".to_owned(), Some("Whitlow, Margaret".to_owned())));
        assert_eq!(person("Fixture Press, Inc., Bucharest"), ("Fixture Press, Inc., Bucharest".to_owned(), None));
    }

    #[test]
    fn language_codes_become_bcp_47_tags() {
        for (raw, tag) in
            [("rum", "ro"), ("ron", "ro"), ("mol", "ro"), ("ger", "de"), ("eng", "en"), ("chi", "zh"), ("ro", "ro"), ("en-GB", "en-GB"), ("haw", "haw")]
        {
            assert_eq!(language_tag(raw), Ok(tag.to_owned()), "{raw}");
        }
        assert!(language_tag("not a language").is_err());
        let distinct: BTreeSet<&str> = LANGUAGES.iter().flat_map(|(two, t, b)| [*two, *t, *b]).filter(|c| !c.is_empty()).collect();
        assert_eq!(distinct.len(), LANGUAGES.len() * 2 + LANGUAGES.iter().filter(|(_, _, b)| !b.is_empty()).count(), "no code is listed twice");
    }

    #[test]
    fn dates_keep_their_precision_and_say_when_they_are_approximate() {
        let d = |raw: &str| {
            partial_date(raw)
                .map(|v| (v["value"].as_str().unwrap_or("").to_owned(), v["precision"].as_str().unwrap_or("").to_owned(), v["approximate"] == true))
        };
        assert_eq!(d("1930-04-12"), Some(("1930-04-12".into(), "day".into(), false)));
        assert_eq!(d("1923-05"), Some(("1923-05".into(), "month".into(), false)));
        assert_eq!(d("[1911?]"), Some(("1911".into(), "year".into(), true)));
        assert_eq!(d("c1911."), Some(("1911".into(), "year".into(), false)), "c1911 is a copyright date, not circa");
        assert_eq!(d("c. 1900"), Some(("1900".into(), "year".into(), true)));
        assert_eq!(d("2026-08-01T10:00:00Z"), Some(("2026-08-01".into(), "day".into(), false)));
        assert_eq!(d("n.d."), None);
        assert_eq!(d("12345"), None, "no four-digit year stands alone");
    }

    #[test]
    fn identifiers_are_recognized_in_free_text() {
        assert_eq!(identifier("urn:isbn:978-0-306-40615-7"), ("isbn".into(), "9780306406157".into()));
        assert_eq!(identifier("https://doi.org/10.1000/xyz123"), ("doi".into(), "10.1000/xyz123".into()));
        assert_eq!(identifier("doi:10.1000/xyz123"), ("doi".into(), "10.1000/xyz123".into()));
        assert_eq!(identifier("https://repository.example/items/7"), ("url".into(), "https://repository.example/items/7".into()));
        assert_eq!(identifier("shelfmark B-17"), ("local".into(), "shelfmark B-17".into()));
    }

    #[test]
    fn xml_with_a_dtd_is_refused() {
        let hostile = "<?xml version=\"1.0\"?><!DOCTYPE r [<!ENTITY a \"aaaaaaaaaa\"><!ENTITY b \"&a;&a;&a;&a;\">]><r>&b;</r>";
        assert_eq!(xml(hostile).map(|_| ()).map_err(|e| e.code), Err(Code::ImportInvalid));
    }

    #[test]
    fn language_names_become_tags_and_longer_words_are_not_codes() {
        for (raw, tag) in [("Latin", "la"), ("English", "en"), ("Deutsch", "de"), ("Română", "ro"), ("Ancient Greek", "grc"), ("РУССКИЙ", "ru")] {
            assert_eq!(language_tag(raw), Ok(tag.to_owned()), "{raw}");
        }
        assert_eq!(language_tag("Klingon"), Err("Klingon".to_owned()), "a well-formed word of five to eight letters is a name, not a code");
        let names: BTreeSet<&str> = LANGUAGE_NAMES.iter().map(|(n, _)| *n).collect();
        assert_eq!(names.len(), LANGUAGE_NAMES.len(), "no name is listed twice");
        for (name, tag) in LANGUAGE_NAMES {
            assert_eq!(*name, name.to_lowercase(), "names are matched in lower case");
            assert_eq!(language_tag(tag).as_deref(), Ok(*tag), "{name} stands for a valid tag");
        }
    }

    #[test]
    fn html_loses_its_markup_and_character_references_and_other_text_keeps_them() {
        assert_eq!(plain("<p>Smith &amp; Sons</p><p>Bucharest</p>"), "Smith & Sons Bucharest");
        assert_eq!(plain("<span>A&#x219;a <i>de</i> bine &#8212; &lt;sic&gt;</span>"), "Așa de bine — <sic>");
        assert_eq!(plain("  a < b   and c > d "), "a < b and c > d", "text that is not HTML keeps its characters");
        assert_eq!(plain("Fish &amp; chips"), "Fish &amp; chips");
        assert_eq!(plain("<p>&#0; &bogus; & stays</p>"), "&#0; &bogus; & stays", "unknown or control references are kept as written");
    }

    #[test]
    fn language_maps_and_iiif_2_values_give_text_with_its_language() {
        assert_eq!(localized(&json!({"en": ["Harbor"], "none": ["1r"]})), vec![(Some("en".to_owned()), "Harbor".to_owned()), (None, "1r".to_owned())]);
        assert_eq!(
            localized(&json!([{"@value": "Hafen", "@language": "de"}, "<b>Port</b>"])),
            vec![(Some("de".to_owned()), "Hafen".to_owned()), (None, "Port".to_owned())]
        );
        assert_eq!(localized(&json!({"ro": "Portul"})), vec![(Some("ro".to_owned()), "Portul".to_owned())], "OPDS 2 maps hold strings");
        assert!(localized(&json!(17)).is_empty());
    }

    #[test]
    fn pages_sort_in_natural_order() {
        let mut names = vec!["p10.png", "p9.png", "p100.png", "p1.png"];
        names.sort_by_key(|n| natural_key(n));
        assert_eq!(names, ["p1.png", "p9.png", "p10.png", "p100.png"]);
    }

    #[test]
    fn acquisition_links_become_files_addresses_or_notes() {
        let mut rec = Rec::default();
        for (rel, href) in [
            ("http://opds-spec.org/acquisition/open-access", "books/the%20harbor.txt"),
            ("http://opds-spec.org/acquisition", "books/the%20harbor.txt"),
            ("http://opds-spec.org/acquisition/open-access", "https://repository.example/b.epub"),
            ("http://opds-spec.org/acquisition/open-access", "https://repository.example/b.epub"),
            ("http://opds-spec.org/acquisition/open-access", "/api/v1/catalogs/demo/artifacts/a/content?disposition=attachment"),
            ("http://opds-spec.org/acquisition/borrow", "https://library.example/loan/7"),
            ("http://opds-spec.org/image", "covers/7.png"),
            ("http://opds-spec.org/acquisition/open-access", "bad%ZZname.txt"),
        ] {
            acquisition(&mut rec, rel, href);
        }
        assert_eq!(rec.files, ["books/the harbor.txt", "bad%ZZname.txt"]);
        assert_eq!(rec.identifiers, [("url".to_owned(), "https://repository.example/b.epub".to_owned())]);
        assert_eq!(
            rec.notes,
            [
                "acquisition link on the source's server: /api/v1/catalogs/demo/artifacts/a/content?disposition=attachment",
                "offered by the source (borrow) at https://library.example/loan/7"
            ]
        );
    }

    #[test]
    fn keys_keep_safe_characters_and_one_dash_for_each_run_of_others() {
        assert_eq!(clean_key("iiif-https://images.example/m"), "iiif-https-images.example-m");
        assert_eq!(clean_key(" Ab_c.D "), "ab_c.d");
        assert_eq!(clean_key("::"), "");
    }
}
