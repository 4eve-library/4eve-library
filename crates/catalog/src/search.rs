//! Lexical search over an audience-specific index with explanations.

use crate::normalize::{fold, identifier_key, query_identifier_keys, tokens};
use four_eve_core::digest::Sha256Digest;
use four_eve_core::error::{Code, Error, Result};
use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::Instant;

pub const MAX_CANDIDATES: usize = 5000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortOrder {
    #[default]
    Relevance,
    Title,
    YearAsc,
    YearDesc,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchRequest {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub formats: Vec<String>,
    #[serde(default)]
    pub subjects: Vec<String>,
    #[serde(default)]
    pub year_from: Option<i32>,
    #[serde(default)]
    pub year_to: Option<i32>,
    #[serde(default)]
    pub readable_only: bool,
    #[serde(default)]
    pub sort: SortOrder,
    #[serde(default)]
    pub page_size: Option<usize>,
    #[serde(default)]
    pub cursor: Option<String>,
    /// Editions hidden by restrictions in force now (withdrawals, disputes, expired display
    /// grants) that the index, built from the release, still contains. Set by the server; never
    /// read from or written to requests.
    #[serde(skip)]
    pub exclude: std::collections::BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub collection_id: String,
    pub collection_title: String,
    pub release_sequence: u64,
    pub release_sha256: String,
    pub release_created: String,
    pub audience: String,
    pub built_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchReason {
    pub field: String,
    pub terms: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditionHit {
    pub rank: usize,
    pub edition_id: String,
    pub work_id: String,
    pub title: String,
    pub alternate_titles: String,
    pub contributors: Vec<String>,
    pub language: String,
    pub year: Option<i32>,
    pub date: Option<String>,
    pub formats: Vec<String>,
    pub subjects: Vec<String>,
    pub publisher: Option<String>,
    pub identifiers: Vec<String>,
    pub readable: bool,
    /// Source institution named on the edition, if any.
    pub source: Option<String>,
    /// Display label of the governing licence (or rights basis when no licence is named).
    pub license: Option<String>,
    pub reasons: Vec<MatchReason>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkGroup {
    pub work_id: String,
    pub work_title: String,
    pub editions: Vec<EditionHit>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FacetCount {
    pub value: String,
    pub count: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Facets {
    pub languages: Vec<FacetCount>,
    pub formats: Vec<FacetCount>,
    pub subjects: Vec<FacetCount>,
    pub decades: Vec<FacetCount>,
    pub readable: usize,
    pub metadata_only: usize,
    pub year_unknown: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    pub snapshot: Snapshot,
    pub query: String,
    pub interpretation: Vec<String>,
    pub corrected_query: Option<String>,
    pub total_editions: usize,
    pub total_works: usize,
    pub truncated: bool,
    pub groups: Vec<WorkGroup>,
    pub facets: Facets,
    pub next_cursor: Option<String>,
    pub elapsed_us: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Title,
    Author,
    Subject,
    Ids,
    Publisher,
    Place,
    Text,
}

impl Field {
    fn parse(name: &str) -> Option<Field> {
        Some(match name {
            "title" => Field::Title,
            "author" | "contributor" | "by" => Field::Author,
            "subject" | "topic" => Field::Subject,
            "id" | "isbn" | "doi" | "identifier" => Field::Ids,
            "publisher" => Field::Publisher,
            "place" => Field::Place,
            "text" | "fulltext" => Field::Text,
            _ => return None,
        })
    }

    fn columns(self) -> &'static str {
        match self {
            Field::Title => "{title alt}",
            Field::Author => "{contributors}",
            Field::Subject => "{subjects}",
            Field::Ids => "{ids}",
            Field::Publisher => "{publisher place}",
            Field::Place => "{place}",
            Field::Text => "{fulltext}",
        }
    }
}

#[derive(Debug, Clone)]
struct Term {
    raw: String,
    tokens: Vec<String>,
    field: Option<Field>,
    field_name: Option<String>,
    phrase: bool,
    prefix: bool,
    negated: bool,
}

#[derive(Debug, Default)]
struct Parsed {
    terms: Vec<Term>,
    identifier_keys: Vec<String>,
    languages: Vec<String>,
    formats: Vec<String>,
    year_from: Option<i32>,
    year_to: Option<i32>,
    interpretation: Vec<String>,
}

fn parse_year_range(text: &str) -> Result<(Option<i32>, Option<i32>)> {
    let bad = || Error::new(Code::SearchQueryInvalid, format!("invalid year range {text:?}; use 1884 or 1880..1900"));
    let parse = |s: &str| if s.is_empty() { Ok(None) } else { s.parse::<i32>().map(Some).map_err(|_| bad()) };
    match text.split_once("..") {
        Some((a, b)) => Ok((parse(a)?, parse(b)?)),
        None => {
            let y = parse(text)?.ok_or_else(bad)?;
            Ok((Some(y), Some(y)))
        }
    }
}

fn parse_query(query: &str) -> Result<Parsed> {
    if query.len() > 1000 {
        return Err(Error::new(Code::SearchQueryInvalid, "query is too long"));
    }
    let chars: Vec<char> = query.chars().collect();
    let mut i = 0;
    let mut parsed = Parsed::default();
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let mut negated = false;
        if chars[i] == '-' && i + 1 < chars.len() && !chars[i + 1].is_whitespace() {
            negated = true;
            i += 1;
        }
        let mut field_name = None;
        let mut j = i;
        while j < chars.len() && chars[j].is_ascii_alphabetic() {
            j += 1;
        }
        if j > i && j < chars.len() && chars[j] == ':' {
            let name: String = chars[i..j].iter().collect::<String>().to_ascii_lowercase();
            let known = Field::parse(&name).is_some() || matches!(name.as_str(), "lang" | "language" | "format" | "year");
            if known {
                field_name = Some(name);
                i = j + 1;
            }
        }
        let quoted = i < chars.len() && chars[i] == '"';
        let text: String = if quoted {
            let start = i + 1;
            let mut end = start;
            while end < chars.len() && chars[end] != '"' {
                end += 1;
            }
            i = (end + 1).min(chars.len());
            chars[start..end.min(chars.len())].iter().collect()
        } else {
            let start = i;
            while i < chars.len() && !chars[i].is_whitespace() {
                i += 1;
            }
            chars[start..i].iter().collect()
        };
        match field_name.as_deref() {
            Some("lang" | "language") => {
                parsed.languages.push(text.to_ascii_lowercase());
                parsed.interpretation.push(format!("language = {text}"));
                continue;
            }
            Some("format") => {
                parsed.formats.push(text.to_ascii_lowercase());
                parsed.interpretation.push(format!("format = {text}"));
                continue;
            }
            Some("year") => {
                let (a, b) = parse_year_range(&text)?;
                parsed.year_from = a;
                parsed.year_to = b;
                parsed.interpretation.push(format!("year {text}"));
                continue;
            }
            _ => {}
        }
        let field = field_name.as_deref().and_then(Field::parse);
        if field == Some(Field::Ids) || (field.is_none() && !quoted && !negated) {
            let keys = if field == Some(Field::Ids) {
                let mut k = query_identifier_keys(&text);
                k.push(identifier_key(field_name.as_deref().unwrap_or("id"), &text));
                k
            } else {
                query_identifier_keys(&text)
            };
            if !keys.is_empty() {
                parsed.identifier_keys.extend(keys);
                parsed.interpretation.push(format!("identifier {text}"));
                continue;
            }
        }
        let toks = tokens(&text);
        if toks.is_empty() {
            continue;
        }
        parsed.interpretation.push(match (&field_name, negated, quoted || toks.len() > 1) {
            (Some(f), false, true) => format!("{f} contains phrase \"{}\"", toks.join(" ")),
            (Some(f), false, false) => format!("{f} contains {}", toks.join(" ")),
            (_, true, _) => format!("exclude {}", toks.join(" ")),
            (None, false, true) => format!("phrase \"{}\"", toks.join(" ")),
            (None, false, false) => format!("any field contains {}", toks.join(" ")),
        });
        parsed.terms.push(Term { raw: text, phrase: quoted || toks.len() > 1, tokens: toks, field, field_name, prefix: false, negated });
    }
    if let Some(last) = parsed.terms.iter_mut().rev().find(|t| !t.negated && !t.phrase && t.field.is_none()) {
        if last.tokens.len() == 1 && last.tokens[0].chars().count() >= 3 {
            last.prefix = true;
        }
    }
    if parsed.terms.iter().all(|t| t.negated) && !parsed.terms.is_empty() {
        return Err(Error::new(Code::SearchQueryInvalid, "a query cannot consist only of exclusions"));
    }
    Ok(parsed)
}

fn fts_expression(terms: &[Term]) -> Option<String> {
    let render = |t: &Term| {
        let body = format!("\"{}\"{}", t.tokens.join(" ").replace('"', ""), if t.prefix { "*" } else { "" });
        match t.field {
            Some(f) => format!("{}: {body}", f.columns()),
            None => body,
        }
    };
    let positive: Vec<String> = terms.iter().filter(|t| !t.negated).map(render).collect();
    if positive.is_empty() {
        return None;
    }
    let mut expr = positive.join(" AND ");
    for t in terms.iter().filter(|t| t.negated) {
        expr = format!("({expr}) NOT {}", render(t));
    }
    Some(expr)
}

#[derive(Debug, Clone)]
struct Row {
    edition_id: String,
    work_id: String,
    title: String,
    work_title: String,
    language: String,
    year: Option<i32>,
    date: Option<String>,
    contributors: Vec<String>,
    formats: Vec<String>,
    subjects: Vec<String>,
    publisher: Option<String>,
    identifiers: Vec<String>,
    readable: bool,
    folded: [String; 6],
    display_alt: String,
    sort_title: String,
    source: Option<String>,
    license: Option<String>,
    score: f64,
    tier: u8,
}

const ROW_COLUMNS: &str = "e.edition_id, e.work_id, e.title, e.work_title, e.language, e.year, e.date_display, e.contributors, e.formats, e.subjects, e.publisher, e.identifiers, e.readable, e.f_title, e.f_alt, e.f_contrib, e.f_subjects, e.f_ids, e.f_publisher, e.display_alt, e.sort_title, e.source, e.license";

fn row_from(r: &rusqlite::Row<'_>, score: f64) -> rusqlite::Result<Row> {
    let list = |i: usize| -> rusqlite::Result<Vec<String>> { Ok(serde_json::from_str(&r.get::<_, String>(i)?).unwrap_or_default()) };
    Ok(Row {
        edition_id: r.get(0)?,
        work_id: r.get(1)?,
        title: r.get(2)?,
        work_title: r.get(3)?,
        language: r.get(4)?,
        year: r.get(5)?,
        date: r.get(6)?,
        contributors: list(7)?,
        formats: list(8)?,
        subjects: list(9)?,
        publisher: r.get(10)?,
        identifiers: list(11)?,
        readable: r.get(12)?,
        folded: [r.get(13)?, r.get(14)?, r.get(15)?, r.get(16)?, r.get(17)?, r.get(18)?],
        display_alt: r.get(19)?,
        sort_title: r.get(20)?,
        source: r.get(21)?,
        license: r.get(22)?,
        score,
        tier: 2,
    })
}

pub struct Index {
    conn: Connection,
    snapshot: Snapshot,
}

fn sql_err(e: rusqlite::Error) -> Error {
    Error::new(Code::IoError, format!("search index: {e}"))
}

impl Index {
    pub fn open(path: &Path) -> Result<Index> {
        if !path.exists() {
            return Err(Error::new(Code::IndexMissing, format!("no search index at {}; run `4eve catalog build`", path.display())));
        }
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(sql_err)?;
        let mut meta = BTreeMap::new();
        {
            let mut stmt = conn.prepare("SELECT key, value FROM meta").map_err(sql_err)?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(sql_err)?;
            for row in rows {
                let (k, v) = row.map_err(sql_err)?;
                meta.insert(k, v);
            }
        }
        if meta.get("index_schema").map(String::as_str) != Some(crate::index::INDEX_SCHEMA)
            || meta.get("normalizer").map(String::as_str) != Some(crate::normalize::NORMALIZER_VERSION)
        {
            return Err(Error::new(Code::IndexStale, "the search index was built by an incompatible version; rebuild it"));
        }
        let get = |k: &str| meta.get(k).cloned().unwrap_or_default();
        let snapshot = Snapshot {
            collection_id: get("collection_id"),
            collection_title: get("collection_title"),
            release_sequence: get("release_sequence").parse().unwrap_or(0),
            release_sha256: get("release_sha256"),
            release_created: get("release_created"),
            audience: get("audience"),
            built_at: get("built_at"),
        };
        Ok(Index { conn, snapshot })
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    pub fn edition_count(&self) -> Result<u64> {
        self.conn.query_row("SELECT count(*) FROM editions", [], |r| r.get::<_, i64>(0)).map(|n| n as u64).map_err(sql_err)
    }

    fn candidates(&self, parsed: &Parsed) -> Result<(Vec<Row>, bool)> {
        let mut rows: BTreeMap<String, Row> = BTreeMap::new();
        let mut truncated = false;
        if !parsed.identifier_keys.is_empty() {
            let sql = format!("SELECT {ROW_COLUMNS} FROM identifiers i JOIN editions e ON e.edition_id = i.edition_id WHERE i.key = ?1");
            let mut stmt = self.conn.prepare(&sql).map_err(sql_err)?;
            for key in &parsed.identifier_keys {
                let found = stmt.query_map(params![key], |r| row_from(r, f64::MIN)).map_err(sql_err)?;
                for row in found {
                    let mut row = row.map_err(sql_err)?;
                    row.tier = 0;
                    rows.insert(row.edition_id.clone(), row);
                }
            }
        }
        if let Some(expr) = fts_expression(&parsed.terms) {
            let sql = format!(
                "SELECT {ROW_COLUMNS}, bm25(fts, 10.0, 6.0, 8.0, 3.0, 20.0, 2.0, 2.0, 1.0) AS score FROM fts JOIN editions e ON e.rowid = fts.rowid WHERE fts MATCH ?1 ORDER BY score, e.edition_id LIMIT {}",
                MAX_CANDIDATES + 1
            );
            let mut stmt = self.conn.prepare(&sql).map_err(sql_err)?;
            let found = stmt.query_map(params![expr], |r| {
                // The score follows the ROW_COLUMNS list.
                let score: f64 = r.get(ROW_COLUMNS.split(',').count())?;
                row_from(r, score)
            });
            let found = found.map_err(|e| Error::new(Code::SearchQueryInvalid, format!("query could not be interpreted: {e}")))?;
            let folded_query = parsed.terms.iter().filter(|t| !t.negated).flat_map(|t| t.tokens.clone()).collect::<Vec<_>>().join(" ");
            for row in found {
                let mut row = row.map_err(sql_err)?;
                if rows.len() >= MAX_CANDIDATES {
                    truncated = true;
                    break;
                }
                if rows.contains_key(&row.edition_id) {
                    continue;
                }
                if row.folded[0] == folded_query {
                    row.tier = 1;
                }
                rows.insert(row.edition_id.clone(), row);
            }
        } else if parsed.identifier_keys.is_empty() {
            let sql = format!("SELECT {ROW_COLUMNS} FROM editions e ORDER BY e.sort_title, e.edition_id LIMIT {}", MAX_CANDIDATES + 1);
            let mut stmt = self.conn.prepare(&sql).map_err(sql_err)?;
            let found = stmt.query_map([], |r| row_from(r, 0.0)).map_err(sql_err)?;
            for row in found {
                let row = row.map_err(sql_err)?;
                if rows.len() >= MAX_CANDIDATES {
                    truncated = true;
                    break;
                }
                rows.insert(row.edition_id.clone(), row);
            }
        }
        Ok((rows.into_values().collect(), truncated))
    }

    fn vocab_has(&self, token: &str) -> Result<bool> {
        let n: i64 = self.conn.query_row("SELECT count(*) FROM vocab WHERE term = ?1", params![token], |r| r.get(0)).map_err(sql_err)?;
        Ok(n > 0)
    }

    fn closest(&self, token: &str) -> Result<Option<String>> {
        let len = token.chars().count();
        if len < 3 {
            return Ok(None);
        }
        let max = if len <= 4 { 1 } else { 2 };
        let mut stmt = self.conn.prepare("SELECT term, doc FROM vocab WHERE length(term) BETWEEN ?1 AND ?2").map_err(sql_err)?;
        let rows =
            stmt.query_map(params![(len - max.min(len)) as i64, (len + max) as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(sql_err)?;
        let mut best: Option<(usize, i64, String)> = None;
        for row in rows {
            let (term, doc) = row.map_err(sql_err)?;
            let d = strsim::damerau_levenshtein(token, &term);
            if d == 0 || d > max {
                continue;
            }
            let better = match &best {
                None => true,
                Some((bd, bdoc, bterm)) => (d, -doc, term.as_str()) < (*bd, -*bdoc, bterm.as_str()),
            };
            if better {
                best = Some((d, doc, term));
            }
        }
        Ok(best.map(|(_, _, t)| t))
    }

    fn suggest(&self, parsed: &Parsed) -> Result<Option<String>> {
        let mut changed = false;
        let mut parts = Vec::new();
        for term in parsed.terms.iter().filter(|t| !t.negated) {
            let mut toks = Vec::new();
            for tok in &term.tokens {
                if self.vocab_has(tok)? {
                    toks.push(tok.clone());
                } else if let Some(alt) = self.closest(tok)? {
                    toks.push(alt);
                    changed = true;
                } else {
                    toks.push(tok.clone());
                }
            }
            let text = if term.phrase { format!("\"{}\"", toks.join(" ")) } else { toks.join(" ") };
            parts.push(match &term.field_name {
                Some(f) => format!("{f}:{text}"),
                None => text,
            });
        }
        Ok(changed.then(|| parts.join(" ")))
    }

    pub fn search(&self, request: &SearchRequest) -> Result<SearchResponse> {
        let started = Instant::now();
        let mut response = self.search_once(request, &request.query)?;
        if response.total_editions == 0 && request.cursor.is_none() {
            let parsed = parse_query(&request.query)?;
            if let Some(suggestion) = self.suggest(&parsed)? {
                let mut corrected = self.search_once(request, &suggestion)?;
                if corrected.total_editions > 0 {
                    corrected.query = request.query.clone();
                    corrected.corrected_query = Some(suggestion);
                    response = corrected;
                }
            }
        }
        response.elapsed_us = started.elapsed().as_micros() as u64;
        Ok(response)
    }

    fn search_once(&self, request: &SearchRequest, query: &str) -> Result<SearchResponse> {
        let parsed = parse_query(query)?;
        let (mut rows, truncated) = self.candidates(&parsed)?;
        let langs: Vec<String> = request.languages.iter().chain(parsed.languages.iter()).map(|l| l.to_ascii_lowercase()).collect();
        let formats: Vec<String> = request.formats.iter().chain(parsed.formats.iter()).map(|f| f.to_ascii_lowercase()).collect();
        let subjects: Vec<String> = request.subjects.iter().map(|s| fold(s)).collect();
        let year_from = request.year_from.or(parsed.year_from);
        let year_to = request.year_to.or(parsed.year_to);
        rows.retain(|r| {
            !request.exclude.contains(&r.edition_id)
                && (langs.is_empty()
                    || langs.iter().any(|l| r.language.to_ascii_lowercase() == *l || r.language.to_ascii_lowercase().starts_with(&format!("{l}-"))))
                && (formats.is_empty() || r.formats.iter().any(|f| formats.contains(f)))
                && (subjects.is_empty() || r.subjects.iter().any(|s| subjects.contains(&fold(s))))
                && (year_from.is_none() || r.year.is_some_and(|y| Some(y) >= year_from))
                && (year_to.is_none() || r.year.is_some_and(|y| Some(y) <= year_to))
                && (!request.readable_only || r.readable)
        });
        let browse = parsed.terms.is_empty() && parsed.identifier_keys.is_empty();
        match (request.sort, browse) {
            (SortOrder::Relevance, false) => rows.sort_by(|a, b| a.tier.cmp(&b.tier).then(a.score.total_cmp(&b.score)).then(a.edition_id.cmp(&b.edition_id))),
            (SortOrder::Relevance | SortOrder::Title, _) => rows.sort_by(|a, b| a.sort_title.cmp(&b.sort_title).then(a.edition_id.cmp(&b.edition_id))),
            (SortOrder::YearAsc, _) => {
                rows.sort_by(|a, b| (a.year.is_none(), a.year, &a.sort_title, &a.edition_id).cmp(&(b.year.is_none(), b.year, &b.sort_title, &b.edition_id)))
            }
            (SortOrder::YearDesc, _) => rows.sort_by(|a, b| {
                (a.year.is_none(), std::cmp::Reverse(a.year), &a.sort_title, &a.edition_id).cmp(&(
                    b.year.is_none(),
                    std::cmp::Reverse(b.year),
                    &b.sort_title,
                    &b.edition_id,
                ))
            }),
        }
        let facets = facets(&rows);
        // Works in rank order with the ranks of their editions; hits (and their explanations)
        // are built only for the page that is returned.
        let mut order: Vec<&str> = Vec::new();
        let mut members: HashMap<&str, Vec<usize>> = HashMap::new();
        for (rank, row) in rows.iter().enumerate() {
            members
                .entry(row.work_id.as_str())
                .or_insert_with(|| {
                    order.push(row.work_id.as_str());
                    Vec::new()
                })
                .push(rank);
        }
        let total_works = order.len();
        let key = request_key(request, query);
        let offset = match &request.cursor {
            Some(c) => decode_cursor(c, &self.snapshot.release_sha256, &key)?,
            None => 0,
        };
        let page_size = request.page_size.unwrap_or(20).clamp(1, 100);
        let hit = |rank: usize| {
            let row = &rows[rank];
            EditionHit {
                rank: rank + 1,
                edition_id: row.edition_id.clone(),
                work_id: row.work_id.clone(),
                title: row.title.clone(),
                alternate_titles: row.display_alt.clone(),
                contributors: row.contributors.clone(),
                language: row.language.clone(),
                year: row.year,
                date: row.date.clone(),
                formats: row.formats.clone(),
                subjects: row.subjects.clone(),
                publisher: row.publisher.clone(),
                identifiers: row.identifiers.clone(),
                readable: row.readable,
                source: row.source.clone(),
                license: row.license.clone(),
                reasons: explain(row, &parsed),
            }
        };
        let page: Vec<WorkGroup> = order
            .iter()
            .skip(offset)
            .take(page_size)
            .map(|work| {
                let ranks = &members[work];
                WorkGroup { work_id: (*work).to_owned(), work_title: rows[ranks[0]].work_title.clone(), editions: ranks.iter().map(|&r| hit(r)).collect() }
            })
            .collect();
        let next = offset + page.len();
        Ok(SearchResponse {
            snapshot: self.snapshot.clone(),
            query: query.to_owned(),
            interpretation: parsed.interpretation.clone(),
            corrected_query: None,
            total_editions: rows.len(),
            total_works,
            truncated,
            groups: page,
            facets,
            next_cursor: (next < total_works).then(|| encode_cursor(&self.snapshot.release_sha256, &key, next)),
            elapsed_us: 0,
        })
    }
}

fn request_key(request: &SearchRequest, query: &str) -> String {
    let mut r = request.clone();
    r.cursor = None;
    r.page_size = None;
    r.query = query.to_owned();
    Sha256Digest::of_bytes(serde_json::to_string(&r).unwrap_or_default().as_bytes()).hex()[..16].to_owned()
}

fn encode_cursor(snapshot: &str, key: &str, offset: usize) -> String {
    let raw = format!("{}:{key}:{offset}", &snapshot[..snapshot.len().min(16)]);
    raw.bytes().map(|b| format!("{b:02x}")).collect()
}

fn decode_cursor(cursor: &str, snapshot: &str, key: &str) -> Result<usize> {
    let invalid = || Error::new(Code::SearchQueryInvalid, "invalid pagination cursor");
    let bytes: Vec<u8> = (0..cursor.len())
        .step_by(2)
        .map(|i| cursor.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()))
        .collect::<Option<Vec<u8>>>()
        .ok_or_else(invalid)?;
    let text = String::from_utf8(bytes).map_err(|_| invalid())?;
    let mut parts = text.split(':');
    let (s, k, o) = (parts.next().ok_or_else(invalid)?, parts.next().ok_or_else(invalid)?, parts.next().ok_or_else(invalid)?);
    if s != &snapshot[..snapshot.len().min(16)] {
        return Err(Error::new(Code::SearchSnapshotChanged, "the catalog changed since this page was produced; start again from the first page"));
    }
    if k != key {
        return Err(invalid());
    }
    o.parse().map_err(|_| invalid())
}

fn has_token(field: &str, token: &str, prefix: bool) -> bool {
    field.split([' ', '|']).any(|w| if prefix { w.starts_with(token) } else { w == token })
}

fn explain(row: &Row, parsed: &Parsed) -> Vec<MatchReason> {
    let mut reasons = Vec::new();
    if row.tier == 0 {
        reasons.push(MatchReason { field: "identifier".into(), terms: vec![], note: Some("exact identifier match".into()) });
    }
    if row.tier == 1 {
        reasons.push(MatchReason { field: "title".into(), terms: vec![], note: Some("exact title match".into()) });
    }
    const NAMES: [&str; 6] = ["title", "alternate_title", "contributor", "subject", "identifier", "publisher"];
    let display = [
        row.title.to_lowercase(),
        row.display_alt.to_lowercase(),
        row.contributors.join(" | ").to_lowercase(),
        row.subjects.join(" | ").to_lowercase(),
        row.identifiers.join(" | ").to_lowercase(),
        row.publisher.clone().unwrap_or_default().to_lowercase(),
    ];
    for term in parsed.terms.iter().filter(|t| !t.negated) {
        let mut matched_any = false;
        for (i, name) in NAMES.iter().enumerate() {
            let last = term.tokens.len().saturating_sub(1);
            let whole = term.tokens.iter().all(|tok| has_token(&row.folded[i], tok, false));
            let prefixed = whole || term.tokens.iter().enumerate().all(|(n, tok)| has_token(&row.folded[i], tok, term.prefix && n == last));
            if prefixed {
                matched_any = true;
                let mut notes = Vec::new();
                if !whole {
                    notes.push("word beginning");
                }
                if !display[i].contains(&term.raw.to_lowercase()) {
                    notes.push("matched ignoring accents, case or punctuation");
                }
                reasons.push(MatchReason { field: (*name).to_owned(), terms: term.tokens.clone(), note: (!notes.is_empty()).then(|| notes.join("; ")) });
            }
        }
        if !matched_any {
            reasons.push(MatchReason { field: "full_text".into(), terms: term.tokens.clone(), note: None });
        }
    }
    reasons
}

fn facets(rows: &[Row]) -> Facets {
    let mut f = Facets::default();
    let mut langs: BTreeMap<String, usize> = BTreeMap::new();
    let mut formats: BTreeMap<String, usize> = BTreeMap::new();
    let mut subjects: BTreeMap<String, usize> = BTreeMap::new();
    let mut decades: BTreeMap<String, usize> = BTreeMap::new();
    for r in rows {
        *langs.entry(r.language.clone()).or_default() += 1;
        for fm in &r.formats {
            *formats.entry(fm.clone()).or_default() += 1;
        }
        for s in &r.subjects {
            *subjects.entry(s.clone()).or_default() += 1;
        }
        match r.year {
            Some(y) => *decades.entry(format!("{}s", y.div_euclid(10) * 10)).or_default() += 1,
            None => f.year_unknown += 1,
        }
        if r.readable {
            f.readable += 1;
        } else {
            f.metadata_only += 1;
        }
    }
    let sorted = |m: BTreeMap<String, usize>, limit: usize| {
        let mut v: Vec<FacetCount> = m.into_iter().map(|(value, count)| FacetCount { value, count }).collect();
        v.sort_by(|a, b| b.count.cmp(&a.count).then(a.value.cmp(&b.value)));
        v.truncate(limit);
        v
    };
    f.languages = sorted(langs, 50);
    f.formats = sorted(formats, 20);
    f.subjects = sorted(subjects, 25);
    let mut d: Vec<FacetCount> = decades.into_iter().map(|(value, count)| FacetCount { value, count }).collect();
    d.sort_by(|a, b| a.value.cmp(&b.value));
    f.decades = d;
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fields_phrases_years_and_identifiers() {
        let p = parse_query("author:\"Ana Pop\" title:Târgu-Jiu lang:ro year:1880..1900 -draft river 978-0-306-40615-7").expect("parse");
        assert_eq!(p.languages, vec!["ro"]);
        assert_eq!((p.year_from, p.year_to), (Some(1880), Some(1900)));
        assert_eq!(p.identifier_keys, vec!["isbn:9780306406157"]);
        let expr = fts_expression(&p.terms).expect("expr");
        assert_eq!(expr, "({contributors}: \"ana pop\" AND {title alt}: \"targu jiu\" AND \"river\"*) NOT \"draft\"");
        assert!(parse_query("-only").is_err());
        assert!(parse_query("year:abc").is_err());
    }

    #[test]
    fn cursor_round_trip_and_snapshot_guard() {
        let c = encode_cursor("abcdef0123456789ffff", "k1", 40);
        assert_eq!(decode_cursor(&c, "abcdef0123456789ffff", "k1").expect("ok"), 40);
        assert_eq!(decode_cursor(&c, "0000000000000000ffff", "k1").expect_err("changed").code, Code::SearchSnapshotChanged);
    }
}
