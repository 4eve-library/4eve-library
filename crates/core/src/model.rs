//! Versioned protocol documents and catalog records.
//!
//! Every document and record keeps unknown fields in `extensions` so that an
//! older implementation preserves optional additions on round-trip.

use crate::clock::Timestamp;
use crate::digest::Sha256Digest;
use crate::error::{Code, Error, Result};
use crate::ids::{validate_id, validate_language_tag};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub type Extensions = BTreeMap<String, Value>;

pub mod schema {
    pub const FORMAT: &str = "4eve.format/1";
    pub const RELEASE: &str = "4eve.release/1";
    pub const SIGNATURE: &str = "4eve.signature/1";
    pub const TRUST: &str = "4eve.trust/1";
    pub const RECORDS: &str = "4eve.records/1";
    pub const COLLECTION: &str = "4eve.collection/1";
    pub const VERIFICATION_REPORT: &str = "4eve.verification-report/1";
    pub const RESTORE_REPORT: &str = "4eve.restore-report/1";
    pub const MISSING_LIST: &str = "4eve.missing-list/1";
    pub const RESTORE_JOURNAL: &str = "4eve.restore-journal/1";
    pub const DELEGATION: &str = "4eve.delegation/1";
}

pub const BUNDLE_FORMAT: &str = "4eve-bundle";
pub const BUNDLE_VERSION: u32 = 1;
pub const SIGNATURE_CONTEXT: &str = "4eve/release-signature/v1";
/// Domain separation for custodian signatures over a delegation document.
pub const DELEGATION_CONTEXT: &str = "4eve/delegation-signature/v1";
/// `signed_path` of every delegation signature: the same document travels with each release
/// its delegate signs, so the signature cannot name one release directory.
pub const DELEGATION_SIGNED_PATH: &str = "delegation.json";
/// The only delegation scope in version 1: routine releases of one collection.
pub const DELEGATION_SCOPE_ROUTINE: &str = "routine-release";
/// Trust-anchor key role whose signatures count toward the threshold.
pub const ROLE_RELEASE: &str = "release";
/// Trust-anchor key role for a delegate (publisher) key; listed only to revoke it.
pub const ROLE_DELEGATE: &str = "delegate";
pub const SUPPORTED_FEATURES: &[&str] = &["sha256", "ed25519-detached-v1", "ndjson-records-v1"];

/// Check a `family/major` schema string. Unknown families are invalid; other majors are unsupported.
pub fn check_schema(actual: &str, expected: &str) -> Result<()> {
    if actual == expected {
        return Ok(());
    }
    let family = |s: &str| s.split_once('/').map(|(f, _)| f.to_owned());
    if family(actual).is_some() && family(actual) == family(expected) {
        Err(Error::new(Code::SchemaUnsupportedVersion, format!("unsupported schema {actual}; this implementation reads {expected}")))
    } else {
        Err(Error::new(Code::SchemaInvalid, format!("expected schema {expected}, found {actual}")))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Completeness {
    Complete,
    Partial,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FormatDoc {
    pub schema: String,
    pub format: String,
    pub version: u32,
    pub required_features: Vec<String>,
    #[serde(default)]
    pub optional_features: Vec<String>,
    pub completeness: Completeness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<String>,
    #[serde(flatten)]
    pub extensions: Extensions,
}

impl FormatDoc {
    pub fn new(completeness: Completeness, generator: &str) -> Self {
        Self {
            schema: schema::FORMAT.to_owned(),
            format: BUNDLE_FORMAT.to_owned(),
            version: BUNDLE_VERSION,
            required_features: SUPPORTED_FEATURES.iter().map(|s| (*s).to_owned()).collect(),
            optional_features: Vec::new(),
            completeness,
            generator: Some(generator.to_owned()),
            extensions: Extensions::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ReleaseRef {
    pub sequence: u64,
    pub sha256: Sha256Digest,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CuratorRef {
    pub name: String,
    pub key_id: String,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionInfo {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub curators: Vec<CuratorRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub succession: Option<String>,
    #[serde(flatten)]
    pub extensions: Extensions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReleaseKind {
    Complete,
    MetadataOnly,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SegmentEntry {
    pub kind: String,
    pub schema: String,
    pub path: String,
    pub sha256: Sha256Digest,
    pub bytes: u64,
    pub records: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Logical top-level path; the authenticated copy lives at `releases/<n>/files/<path>`.
    pub path: String,
    pub role: String,
    pub sha256: Sha256Digest,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectSummary {
    pub count: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WithdrawnEntry {
    pub target: String,
    pub since_sequence: u64,
    pub reason_code: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SuccessorLink {
    pub collection_id: String,
    pub release: ReleaseRef,
    pub statement: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReleaseDoc {
    pub schema: String,
    pub collection: CollectionInfo,
    pub sequence: u64,
    pub kind: ReleaseKind,
    pub audience: String,
    pub created: Timestamp,
    pub predecessor: Option<ReleaseRef>,
    pub segments: Vec<SegmentEntry>,
    pub files: Vec<FileEntry>,
    pub objects: ObjectSummary,
    #[serde(default)]
    pub withdrawn: Vec<WithdrawnEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub successor_of: Option<SuccessorLink>,
    #[serde(flatten)]
    pub extensions: Extensions,
}

impl ReleaseDoc {
    pub fn dir(sequence: u64) -> String {
        format!("releases/{sequence}")
    }
    pub fn manifest_path(sequence: u64) -> String {
        format!("releases/{sequence}/release.json")
    }
    pub fn file_copy_path(sequence: u64, logical: &str) -> String {
        format!("releases/{sequence}/files/{logical}")
    }
    /// The delegation that authorized the delegate who signed this release, if any.
    pub fn delegation_path(sequence: u64) -> String {
        format!("releases/{sequence}/delegation/delegation.json")
    }
    pub fn delegation_signature_path(sequence: u64, key_id: &str) -> String {
        format!("releases/{sequence}/delegation/signatures/{}.json", key_id.replace(':', "-"))
    }
}

/// The publisher key a delegation authorizes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DelegateKey {
    pub key_id: String,
    pub public_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(flatten)]
    pub extensions: Extensions,
}

/// Authority for a delegate key to sign routine releases of one collection for a bounded
/// period, signed by at least `threshold` custodian keys of the collection's trust anchor
/// (context [`DELEGATION_CONTEXT`]). It travels in-band with each release the delegate signs;
/// it is authenticated only by those custodian signatures, never by the release it accompanies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DelegationDoc {
    pub schema: String,
    pub collection_id: String,
    pub delegate: DelegateKey,
    /// [`DELEGATION_SCOPE_ROUTINE`] in version 1.
    pub scope: String,
    /// Release audiences the delegate may sign for.
    pub audiences: Vec<String>,
    /// The delegate may sign only releases with a higher sequence (no rewriting earlier history).
    pub after_sequence: u64,
    pub valid_from: Timestamp,
    pub valid_until: Timestamp,
    /// Releases signed under this delegation must carry exactly this succession link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub successor_of: Option<SuccessorLink>,
    pub created: Timestamp,
    #[serde(flatten)]
    pub extensions: Extensions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignatureDoc {
    pub schema: String,
    pub algorithm: String,
    pub context: String,
    pub key_id: String,
    pub public_key: String,
    pub signed_path: String,
    pub signed_sha256: Sha256Digest,
    pub signature: String,
    pub created: Timestamp,
    #[serde(flatten)]
    pub extensions: Extensions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectionPointer {
    pub schema: String,
    pub collection_id: String,
    pub title: String,
    pub active_release: ReleaseRef,
    pub note: String,
    #[serde(flatten)]
    pub extensions: Extensions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrustedKey {
    pub key_id: String,
    pub public_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<Timestamp>,
    #[serde(flatten)]
    pub extensions: Extensions,
}

impl TrustedKey {
    /// Custodian keys count toward the threshold; an empty role list means `release`.
    /// A key listed only as `delegate` never counts (it is present to be revoked).
    pub fn counts_toward_threshold(&self) -> bool {
        self.roles.is_empty() || self.roles.iter().any(|r| r == ROLE_RELEASE)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrustAnchor {
    pub collection_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection_title: Option<String>,
    pub keys: Vec<TrustedKey>,
    pub threshold: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_release: Option<ReleaseRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_sequence: Option<u64>,
    #[serde(flatten)]
    pub extensions: Extensions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrustDoc {
    pub schema: String,
    pub label: String,
    pub created: Timestamp,
    pub anchors: Vec<TrustAnchor>,
    #[serde(flatten)]
    pub extensions: Extensions,
}

// ---------------------------------------------------------------------------
// Catalog records (NDJSON segment lines)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Title {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default = "main_kind")]
    pub kind: String,
}

fn main_kind() -> String {
    "main".to_owned()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contributor {
    pub name: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subject {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Identifier {
    pub scheme: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartialDate {
    #[serde(default)]
    pub value: Option<String>,
    pub precision: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approximate: bool,
}

impl PartialDate {
    pub fn unknown() -> Self {
        Self { value: None, precision: "unknown".to_owned(), approximate: false }
    }

    pub fn year(&self) -> Option<i32> {
        self.value.as_deref().and_then(|v| v.get(..4)).and_then(|y| y.parse().ok())
    }

    pub fn validate(&self) -> Result<()> {
        let v = self.value.as_deref().unwrap_or("");
        let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        let ok = match self.precision.as_str() {
            "unknown" => self.value.is_none(),
            "year" => v.len() == 4 && digits(v),
            "month" => v.len() == 7 && digits(&v[..4]) && &v[4..5] == "-" && digits(&v[5..]),
            "day" => v.len() == 10 && digits(&v[..4]) && &v[4..5] == "-" && digits(&v[5..7]) && &v[7..8] == "-" && digits(&v[8..]),
            _ => false,
        };
        if ok { Ok(()) } else { Err(Error::new(Code::SchemaInvalid, format!("invalid date {v:?} for precision {}", self.precision))) }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Relation {
    pub kind: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Accessibility {
    #[serde(default)]
    pub access_modes: Vec<String>,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub hazards: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conforms_to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CorrectionNote {
    pub id: String,
    pub date: Timestamp,
    pub field: String,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkRecord {
    pub id: String,
    pub titles: Vec<Title>,
    #[serde(default)]
    pub contributors: Vec<Contributor>,
    #[serde(default)]
    pub subjects: Vec<Subject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(flatten)]
    pub extensions: Extensions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditionRecord {
    pub id: String,
    pub work_id: String,
    pub title: String,
    #[serde(default)]
    pub alternate_titles: Vec<Title>,
    pub language: String,
    #[serde(default)]
    pub contributors: Vec<Contributor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edition_statement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    pub date: PartialDate,
    #[serde(default)]
    pub identifiers: Vec<Identifier>,
    #[serde(default)]
    pub subjects: Vec<Subject>,
    #[serde(default)]
    pub relations: Vec<Relation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accessibility: Option<Accessibility>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_institution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<String>,
    #[serde(default)]
    pub corrections: Vec<CorrectionNote>,
    #[serde(flatten)]
    pub extensions: Extensions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transformation {
    pub tool: String,
    pub tool_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub performed: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quality {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score_permille: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactRecord {
    pub id: String,
    pub edition_id: String,
    pub sha256: Sha256Digest,
    pub bytes: u64,
    pub media_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_version: Option<String>,
    pub role: String,
    /// Display label only. Never used as a filesystem path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derived_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transformation: Option<Transformation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<Quality>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<u32>,
    /// `text`, `image-only` or `ocr-uncertain`: never present a scan as accessible text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_access: Option<String>,
    /// Whether the exact bytes are included in this bundle.
    pub included: bool,
    #[serde(flatten)]
    pub extensions: Extensions,
}

/// Roles of texts read from a page: machine OCR and transcriptions made or checked by a person.
pub const TEXT_ROLES: [&str; 2] = ["ocr", "transcription"];

/// Texts that a later correction replaces: an OCR text or transcription from which another
/// transcription of the same edition derives. They stay in the bundle as correction history and
/// can still be read and compared, but are not indexed, cited or opened first.
pub fn superseded_texts<'a>(artifacts: impl IntoIterator<Item = &'a ArtifactRecord>) -> std::collections::BTreeSet<String> {
    let list: Vec<&ArtifactRecord> = artifacts.into_iter().collect();
    list.iter()
        .filter(|a| a.role == "transcription")
        .filter_map(|a| a.derived_from.as_ref().map(|parent| (a, parent)))
        .filter(|(a, parent)| list.iter().any(|p| &&p.id == parent && p.edition_id == a.edition_id && TEXT_ROLES.contains(&p.role.as_str())))
        .map(|(_, parent)| parent.clone())
        .collect()
}

/// The order in which an edition's files are offered to a reader: texts before other formats;
/// among texts, current ones before those a correction replaced, then originals, transcriptions,
/// other derived texts and, last, uncertain machine OCR; newer corrections first.
pub fn reading_order<'a>(artifacts: impl IntoIterator<Item = &'a ArtifactRecord>) -> Vec<&'a ArtifactRecord> {
    let mut list: Vec<&ArtifactRecord> = artifacts.into_iter().collect();
    let superseded = superseded_texts(list.iter().copied());
    let rank = |a: &ArtifactRecord| match a.role.as_str() {
        "original" => 0,
        "transcription" => 1,
        "ocr" => 3,
        _ => 2,
    };
    let performed = |a: &ArtifactRecord| a.transformation.as_ref().and_then(|t| t.performed);
    list.sort_by(|x, y| {
        let key = |a: &ArtifactRecord| (!a.media_type.starts_with("text/"), superseded.contains(&a.id), rank(a));
        key(x).cmp(&key(y)).then_with(|| performed(y).cmp(&performed(x))).then_with(|| x.id.cmp(&y.id))
    });
    list
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grant {
    pub actions: Vec<String>,
    pub audience: String,
    #[serde(default = "worldwide")]
    pub territories: Vec<String>,
    #[serde(default)]
    pub purposes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub valid_until: Option<Timestamp>,
    #[serde(default)]
    pub conditions: Vec<String>,
}

fn worldwide() -> Vec<String> {
    vec!["*".to_owned()]
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RightsRecord {
    pub id: String,
    pub target: String,
    pub basis: String,
    pub statement: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<String>,
    #[serde(default)]
    pub grants: Vec<Grant>,
    pub review: Review,
    pub policy_version: String,
    #[serde(flatten)]
    pub extensions: Extensions,
}

/// A typed record as interchange JSON: its fields and its `type`.
pub fn record_value<T: Serialize>(type_name: &str, record: &T) -> Result<Value> {
    let mut body = serde_json::to_value(record).map_err(|e| Error::new(Code::Internal, e.to_string()))?;
    if let Value::Object(m) = &mut body {
        m.insert("type".to_owned(), Value::String(type_name.to_owned()));
    }
    Ok(body)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Work(WorkRecord),
    Edition(EditionRecord),
    Artifact(ArtifactRecord),
    Rights(RightsRecord),
    /// An unknown record type. Preserved verbatim; rejected only if marked critical.
    Unknown {
        record_type: String,
        critical: bool,
        value: Value,
    },
}

impl Record {
    pub fn type_name(&self) -> &str {
        match self {
            Record::Work(_) => "work",
            Record::Edition(_) => "edition",
            Record::Artifact(_) => "artifact",
            Record::Rights(_) => "rights",
            Record::Unknown { record_type, .. } => record_type,
        }
    }

    pub fn id(&self) -> Option<&str> {
        match self {
            Record::Work(r) => Some(&r.id),
            Record::Edition(r) => Some(&r.id),
            Record::Artifact(r) => Some(&r.id),
            Record::Rights(r) => Some(&r.id),
            Record::Unknown { value, .. } => value.get("id").and_then(Value::as_str),
        }
    }

    pub fn from_value(value: Value) -> Result<Record> {
        let Value::Object(mut map) = value else {
            return Err(Error::new(Code::SchemaInvalid, "record is not an object"));
        };
        let record_type = match map.remove("type") {
            Some(Value::String(t)) => t,
            _ => return Err(Error::new(Code::SchemaInvalid, "record has no string \"type\"")),
        };
        let critical = map.get("critical").and_then(Value::as_bool).unwrap_or(false);
        let body = Value::Object(map);
        let parse = |v: Value| -> Result<Record> {
            let invalid = |e: serde_json::Error| Error::new(Code::SchemaInvalid, format!("{record_type} record: {e}"));
            Ok(match record_type.as_str() {
                "work" => Record::Work(serde_json::from_value(v).map_err(invalid)?),
                "edition" => Record::Edition(serde_json::from_value(v).map_err(invalid)?),
                "artifact" => Record::Artifact(serde_json::from_value(v).map_err(invalid)?),
                "rights" => Record::Rights(serde_json::from_value(v).map_err(invalid)?),
                _ => {
                    let mut value = v;
                    if let Value::Object(m) = &mut value {
                        m.insert("type".to_owned(), Value::String(record_type.clone()));
                    }
                    Record::Unknown { record_type: record_type.clone(), critical, value }
                }
            })
        };
        let record = parse(body)?;
        record.validate()?;
        Ok(record)
    }

    pub fn to_value(&self) -> Result<Value> {
        match self {
            Record::Work(r) => record_value("work", r),
            Record::Edition(r) => record_value("edition", r),
            Record::Artifact(r) => record_value("artifact", r),
            Record::Rights(r) => record_value("rights", r),
            Record::Unknown { value, .. } => Ok(value.clone()),
        }
    }

    /// Structural validation beyond the type system.
    pub fn validate(&self) -> Result<()> {
        let lang = |l: &Option<String>| l.as_deref().map_or(Ok(()), validate_language_tag);
        match self {
            Record::Work(w) => {
                validate_id(&w.id)?;
                if w.titles.is_empty() {
                    return Err(Error::new(Code::SchemaInvalid, format!("work {} has no title", w.id)));
                }
                for t in &w.titles {
                    lang(&t.lang)?;
                }
                lang(&w.original_language)
            }
            Record::Edition(e) => {
                validate_id(&e.id)?;
                validate_id(&e.work_id)?;
                validate_language_tag(&e.language)?;
                e.date.validate()?;
                if e.title.trim().is_empty() {
                    return Err(Error::new(Code::SchemaInvalid, format!("edition {} has an empty title", e.id)));
                }
                Ok(())
            }
            Record::Artifact(a) => {
                validate_id(&a.id)?;
                validate_id(&a.edition_id)?;
                if !a.media_type.contains('/') {
                    return Err(Error::new(Code::SchemaInvalid, format!("artifact {} has invalid media type", a.id)));
                }
                Ok(())
            }
            Record::Rights(r) => {
                validate_id(&r.id)?;
                validate_id(&r.target)?;
                Ok(())
            }
            Record::Unknown { critical: true, record_type, .. } => {
                Err(Error::new(Code::RecordUnsupportedCritical, format!("critical record type {record_type:?} is not supported by this implementation")))
            }
            Record::Unknown { .. } => Ok(()),
        }
    }
}

/// Actions that a rights grant may permit.
pub mod action {
    pub const HOLD: &str = "hold";
    pub const COPY: &str = "copy";
    pub const PRESERVE: &str = "preserve";
    pub const INDEX: &str = "index";
    pub const DISPLAY_METADATA: &str = "display_metadata";
    pub const READ: &str = "read";
    pub const LEND: &str = "lend";
    pub const DOWNLOAD: &str = "download";
    pub const PEER_DISTRIBUTE: &str = "peer_distribute";
    pub const OFFLINE_EXPORT: &str = "offline_export";
    pub const TRANSFORM: &str = "transform";
    pub const OCR: &str = "ocr";
    pub const TRANSLATE: &str = "translate";
    pub const MACHINE_PROCESS: &str = "machine_process";
    pub const TRAIN: &str = "train";
    pub const ALL: &[&str] = &[
        HOLD,
        COPY,
        PRESERVE,
        INDEX,
        DISPLAY_METADATA,
        READ,
        LEND,
        DOWNLOAD,
        PEER_DISTRIBUTE,
        OFFLINE_EXPORT,
        TRANSFORM,
        OCR,
        TRANSLATE,
        MACHINE_PROCESS,
        TRAIN,
    ];
}

/// The bundle-level rule shared by every verifier: an included object needs an approved,
/// permanent, worldwide `offline_export` grant for the release audience that started no later
/// than the release.
pub fn permits_offline_distribution(rights: &[&RightsRecord], audience: &str, release_time: Timestamp) -> bool {
    rights.iter().any(|r| {
        r.review.status == "approved"
            && r.basis != "unknown"
            && r.grants.iter().any(|g| {
                g.actions.iter().any(|a| a == action::OFFLINE_EXPORT)
                    && g.audience == audience
                    && g.valid_until.is_none()
                    && g.valid_from.is_none_or(|f| f <= release_time)
                    && g.territories.iter().any(|t| t == "*")
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_fields_survive_round_trip() {
        let v = json!({"type":"work","id":"wrk_aaaaaaaaaaaaaaaaaaaaaaaaaa","titles":[{"value":"River","lang":"en"}],"x-future":{"k":1}});
        let record = Record::from_value(v.clone()).expect("parse");
        let back = record.to_value().expect("value");
        assert_eq!(back["x-future"]["k"], 1);
        assert_eq!(back["titles"][0]["kind"], "main");
    }

    #[test]
    fn unknown_types_are_preserved_unless_critical() {
        let v = json!({"type":"map-overlay","id":"x"});
        assert!(matches!(Record::from_value(v.clone()).expect("ok"), Record::Unknown { critical: false, .. }));
        assert_eq!(Record::from_value(v).expect("ok").to_value().expect("v")["type"], "map-overlay");
        let c = json!({"type":"new-rights-model","critical":true});
        assert_eq!(Record::from_value(c).expect_err("critical").code, Code::RecordUnsupportedCritical);
    }

    #[test]
    fn schema_versions() {
        assert!(check_schema("4eve.release/1", schema::RELEASE).is_ok());
        assert_eq!(check_schema("4eve.release/2", schema::RELEASE).expect_err("v2").code, Code::SchemaUnsupportedVersion);
        assert_eq!(check_schema("other/1", schema::RELEASE).expect_err("other").code, Code::SchemaInvalid);
    }

    #[test]
    fn dates_with_precision() {
        let ok = [("1884", "year"), ("1884-05", "month"), ("1884-05-12", "day")];
        for (v, p) in ok {
            PartialDate { value: Some(v.into()), precision: p.into(), approximate: false }.validate().expect(v);
        }
        PartialDate::unknown().validate().expect("unknown");
        assert!(PartialDate { value: Some("84".into()), precision: "year".into(), approximate: false }.validate().is_err());
    }
}
