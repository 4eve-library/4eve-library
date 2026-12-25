//! Stable machine-readable error codes, process exit codes and findings.
//!
//! Codes are part of the public contract (see `spec/v1/error-codes.json`).
//! Never rename or renumber an existing code; add new ones instead.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Stable process exit codes used by the `4eve` CLI and the independent verifier.
pub mod exit {
    pub const OK: u8 = 0;
    pub const FAILURE: u8 = 1;
    pub const USAGE: u8 = 2;
    pub const VERIFICATION_FAILED: u8 = 3;
    pub const INCOMPLETE: u8 = 4;
    pub const DENIED: u8 = 5;
    pub const CONFLICT: u8 = 6;
    pub const RESOURCES: u8 = 7;
    pub const DESTINATION_EXISTS: u8 = 8;
    pub const UNSUPPORTED: u8 = 9;
    pub const INTERRUPTED: u8 = 10;
    pub const NOT_FOUND: u8 = 11;
    pub const INVALID_INPUT: u8 = 12;
}

macro_rules! codes {
    ($( $variant:ident = $text:literal, $exit:ident, $doc:literal; )*) => {
        /// A stable error or finding code.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Code { $( #[doc = $doc] $variant, )* }

        impl Code {
            pub const ALL: &'static [Code] = &[ $( Code::$variant, )* ];

            pub fn as_str(self) -> &'static str {
                match self { $( Code::$variant => $text, )* }
            }

            pub fn exit_code(self) -> u8 {
                match self { $( Code::$variant => exit::$exit, )* }
            }

            pub fn description(self) -> &'static str {
                match self { $( Code::$variant => $doc, )* }
            }

            pub fn parse(text: &str) -> Option<Code> {
                match text { $( $text => Some(Code::$variant), )* _ => None }
            }
        }
    };
}

codes! {
    Internal = "INTERNAL", FAILURE, "Unexpected internal failure.";
    Usage = "USAGE", USAGE, "Invalid command-line usage.";
    IoError = "IO_ERROR", FAILURE, "A filesystem or device operation failed.";
    NotFound = "NOT_FOUND", NOT_FOUND, "The requested item does not exist or is not visible to this audience.";
    JsonInvalid = "JSON_INVALID", VERIFICATION_FAILED, "The document is not valid JSON.";
    JsonBom = "JSON_BOM", VERIFICATION_FAILED, "The document starts with a byte order mark; UTF-8 without BOM is required.";
    JsonInvalidUtf8 = "JSON_INVALID_UTF8", VERIFICATION_FAILED, "The document is not valid UTF-8.";
    JsonDuplicateKey = "JSON_DUPLICATE_KEY", VERIFICATION_FAILED, "An object contains the same key more than once.";
    JsonFloatNotAllowed = "JSON_FLOAT_NOT_ALLOWED", VERIFICATION_FAILED, "Fractional or exponent numbers are not allowed in protocol documents.";
    JsonIntegerOutOfRange = "JSON_INTEGER_OUT_OF_RANGE", VERIFICATION_FAILED, "An integer is outside the interoperable range of +/-(2^53-1).";
    JsonTooDeep = "JSON_TOO_DEEP", VERIFICATION_FAILED, "The document exceeds the maximum nesting depth.";
    JsonTooLarge = "JSON_TOO_LARGE", VERIFICATION_FAILED, "The document, a string, or a collection exceeds a size limit.";
    JsonKeyInvalid = "JSON_KEY_INVALID", VERIFICATION_FAILED, "An object key is not printable ASCII.";
    JsonStringInvalid = "JSON_STRING_INVALID", VERIFICATION_FAILED, "A string contains a forbidden character such as U+0000.";
    FormatMissing = "FORMAT_MISSING", VERIFICATION_FAILED, "format.json is missing; this is not a 4Eve bundle.";
    FormatUnsupportedVersion = "FORMAT_UNSUPPORTED_VERSION", UNSUPPORTED, "The bundle format version is not supported by this implementation.";
    FormatUnsupportedFeature = "FORMAT_UNSUPPORTED_FEATURE", UNSUPPORTED, "The bundle requires a mandatory feature this implementation does not support.";
    SchemaInvalid = "SCHEMA_INVALID", VERIFICATION_FAILED, "A document or record violates its schema.";
    SchemaUnsupportedVersion = "SCHEMA_UNSUPPORTED_VERSION", UNSUPPORTED, "A document uses an unsupported schema major version.";
    RecordUnsupportedCritical = "RECORD_UNSUPPORTED_CRITICAL", UNSUPPORTED, "A record marked critical has an unknown type.";
    RecordDuplicateId = "RECORD_DUPLICATE_ID", VERIFICATION_FAILED, "Two records share the same identifier.";
    RecordDanglingReference = "RECORD_DANGLING_REFERENCE", VERIFICATION_FAILED, "A record refers to an identifier that is not present.";
    PathInvalid = "PATH_INVALID", VERIFICATION_FAILED, "A path is not a valid portable relative path.";
    PathTraversal = "PATH_TRAVERSAL", VERIFICATION_FAILED, "A path attempts to escape its root.";
    PathCollision = "PATH_COLLISION", VERIFICATION_FAILED, "Two paths collide after Unicode normalization and case folding.";
    PathNoncanonical = "PATH_NONCANONICAL", VERIFICATION_FAILED, "A path or name is not in canonical form.";
    ObjectMissing = "OBJECT_MISSING", INCOMPLETE, "A required object is absent.";
    ObjectSizeMismatch = "OBJECT_SIZE_MISMATCH", VERIFICATION_FAILED, "An object has the wrong byte count.";
    ObjectDigestMismatch = "OBJECT_DIGEST_MISMATCH", VERIFICATION_FAILED, "An object's SHA-256 digest does not match.";
    ObjectUnreferenced = "OBJECT_UNREFERENCED", VERIFICATION_FAILED, "An object is present but not part of the authenticated release closure.";
    ObjectNotAuthorized = "OBJECT_NOT_AUTHORIZED", DENIED, "An object is included without a permission for offline distribution to this audience.";
    SegmentMissing = "SEGMENT_MISSING", INCOMPLETE, "A release segment is absent.";
    SegmentDigestMismatch = "SEGMENT_DIGEST_MISMATCH", VERIFICATION_FAILED, "A release segment's digest or size does not match.";
    FileMissing = "FILE_MISSING", INCOMPLETE, "A file listed in the release is absent.";
    FileDigestMismatch = "FILE_DIGEST_MISMATCH", VERIFICATION_FAILED, "A file listed in the release has the wrong digest or size.";
    SupportCopyMismatch = "SUPPORT_COPY_MISMATCH", VERIFICATION_FAILED, "A top-level convenience copy differs from its authenticated copy.";
    SupportCopyMissing = "SUPPORT_COPY_MISSING", OK, "A top-level convenience copy is absent (the authenticated copy remains).";
    BundleUnknownFile = "BUNDLE_UNKNOWN_FILE", OK, "A file outside the defined layout was ignored.";
    ObjectsNotHashed = "OBJECTS_NOT_HASHED", OK, "Objects were checked by presence and size only; digests are verified on read.";
    BundlePartial = "BUNDLE_PARTIAL", INCOMPLETE, "The bundle is a labeled partial salvage, not a complete snapshot.";
    TrustInvalid = "TRUST_INVALID", VERIFICATION_FAILED, "The trust reference is malformed.";
    TrustNoAnchor = "TRUST_NO_ANCHOR", VERIFICATION_FAILED, "The trust reference has no anchor for this collection.";
    SignatureMissing = "SIGNATURE_MISSING", VERIFICATION_FAILED, "A release has no signatures.";
    SignatureInvalid = "SIGNATURE_INVALID", VERIFICATION_FAILED, "A signature does not verify.";
    SignatureDigestMismatch = "SIGNATURE_DIGEST_MISMATCH", VERIFICATION_FAILED, "A signature names a different manifest digest than the bytes present.";
    SignatureUntrustedKey = "SIGNATURE_UNTRUSTED_KEY", VERIFICATION_FAILED, "A signature was made by a key not present in the trust reference.";
    SignatureKeyRevoked = "SIGNATURE_KEY_REVOKED", VERIFICATION_FAILED, "A signature was made by a revoked key.";
    SignatureKeyExpired = "SIGNATURE_KEY_EXPIRED", VERIFICATION_FAILED, "A signature was made outside the key's validity period.";
    SignatureThresholdNotMet = "SIGNATURE_THRESHOLD_NOT_MET", VERIFICATION_FAILED, "Too few distinct trusted keys signed the release.";
    SignatureConflict = "SIGNATURE_CONFLICT", CONFLICT, "A trusted key signed conflicting manifests for the same release.";
    TrustPinnedDigestMismatch = "TRUST_PINNED_DIGEST_MISMATCH", VERIFICATION_FAILED, "The release differs from the digest pinned in the trust reference.";
    ReleaseMissing = "RELEASE_MISSING", VERIFICATION_FAILED, "No verifiable release is present.";
    ReleaseRollback = "RELEASE_ROLLBACK", VERIFICATION_FAILED, "The release is older than the minimum sequence accepted by the trust reference.";
    ReleaseConflict = "RELEASE_CONFLICT", CONFLICT, "Different validly signed manifests exist for the same release sequence.";
    ReleaseHistoryGap = "RELEASE_HISTORY_GAP", OK, "Some historical releases are absent; the active release is still verifiable.";
    ReleasePredecessorMismatch = "RELEASE_PREDECESSOR_MISMATCH", VERIFICATION_FAILED, "A release does not link to the authenticated predecessor.";
    RestoreIncomplete = "RESTORE_INCOMPLETE", INCOMPLETE, "A complete restore is impossible: at least one required item has no valid copy.";
    DestinationExists = "DESTINATION_EXISTS", DESTINATION_EXISTS, "The destination already exists; it will not be overwritten.";
    RestoreStagingExists = "RESTORE_STAGING_EXISTS", DESTINATION_EXISTS, "An interrupted restore exists; resume it or discard it explicitly.";
    RestoreJournalMismatch = "RESTORE_JOURNAL_MISMATCH", CONFLICT, "The interrupted restore belongs to a different release or set of inputs.";
    InsufficientSpace = "INSUFFICIENT_SPACE", RESOURCES, "Not enough free space at the destination.";
    QuotaExceeded = "QUOTA_EXCEEDED", RESOURCES, "The operation would exceed a configured quota.";
    Interrupted = "INTERRUPTED", INTERRUPTED, "The operation was interrupted; durable state is consistent.";
    SourceUnreadable = "SOURCE_UNREADABLE", OK, "A source could not be read and was skipped.";
    PolicyDenied = "POLICY_DENIED", DENIED, "The rights policy does not permit this action.";
    ClockUncertain = "CLOCK_UNCERTAIN", DENIED, "The device time cannot be trusted for a time-limited permission.";
    RightsReviewRequired = "RIGHTS_REVIEW_REQUIRED", DENIED, "Rights have not been reviewed and approved.";
    RightsExpired = "RIGHTS_EXPIRED", DENIED, "The applicable permission has expired.";
    Withdrawn = "WITHDRAWN", DENIED, "The item has been withdrawn.";
    ImportInvalid = "IMPORT_INVALID", INVALID_INPUT, "The import manifest or an imported file is invalid.";
    ImportProvenanceRequired = "IMPORT_PROVENANCE_REQUIRED", INVALID_INPUT, "Imports must declare provenance and source terms.";
    ImportLimitExceeded = "IMPORT_LIMIT_EXCEEDED", INVALID_INPUT, "An import limit (size, count, depth, ratio) was exceeded.";
    ImportUnsafeContent = "IMPORT_UNSAFE_CONTENT", INVALID_INPUT, "A file contains active content, remote resources or unsafe structure.";
    ImportFormatMismatch = "IMPORT_FORMAT_MISMATCH", INVALID_INPUT, "A file's detected format does not match its declared format.";
    ImportDuplicateBytes = "IMPORT_DUPLICATE_BYTES", OK, "Identical bytes already exist; provenance and rights are kept separately.";
    LegacyDigestMismatch = "LEGACY_DIGEST_MISMATCH", VERIFICATION_FAILED, "A legacy inventory does not match its separately trusted digest.";
    CustodyUnrepairable = "CUSTODY_UNREPAIRABLE", INCOMPLETE, "No verified copy was available to repair a missing or damaged custody or bundle copy.";
    SuccessionReviewRequired = "SUCCESSION_REVIEW_REQUIRED", OK, "An item carried over from a predecessor collection must be reviewed again before release.";
    WorkspaceBusy = "WORKSPACE_BUSY", CONFLICT, "Another operation holds the workspace lease; retry when it finishes or after the lease expires.";
    RestrictionsUnpublished = "RESTRICTIONS_UNPUBLISHED", DENIED, "Withdrawals or restrictions recorded since the last release are not in a signed release yet; create a release first.";
    CaseReportInvalid = "CASE_REPORT_INVALID", INVALID_INPUT, "A case report or review request file is malformed or does not match this collection.";
    DelegationInvalid = "DELEGATION_INVALID", VERIFICATION_FAILED, "A publishing delegation is malformed, names another collection, scope or key, or lacks the custodian signatures its trust anchor requires.";
    DelegationExpired = "DELEGATION_EXPIRED", VERIFICATION_FAILED, "A delegated release was created outside the validity period of its delegation.";
    DelegationScopeExceeded = "DELEGATION_SCOPE_EXCEEDED", VERIFICATION_FAILED, "A delegated release goes beyond its delegation (audience, sequence range or succession link).";
    DelegationRevoked = "DELEGATION_REVOKED", VERIFICATION_FAILED, "The delegate key is revoked in the trust reference; releases it signs do not count.";
    ProposalNotFound = "PROPOSAL_NOT_FOUND", NOT_FOUND, "The signing proposal does not exist in this workspace.";
    ProposalStale = "PROPOSAL_STALE", CONFLICT, "The workspace changed after the proposal was opened; discard it and propose again so custodians sign what will be published.";
    UpdateVerificationFailed = "UPDATE_VERIFICATION_FAILED", VERIFICATION_FAILED, "Update metadata or an update artifact failed TUF verification (signatures, thresholds, hashes or lengths).";
    UpdateExpired = "UPDATE_EXPIRED", VERIFICATION_FAILED, "Update metadata has expired; the repository or mirror may be frozen. Obtain a current copy.";
    UpdateRollback = "UPDATE_ROLLBACK", VERIFICATION_FAILED, "Update metadata is older than metadata this installation already trusted.";
    UpdateUnavailable = "UPDATE_UNAVAILABLE", NOT_FOUND, "The update repository or a file it lists could not be read.";
    UpdateNotFound = "UPDATE_NOT_FOUND", NOT_FOUND, "No signed update exists for this version, channel and platform.";
    UpdateNotInRollout = "UPDATE_NOT_IN_ROLLOUT", DENIED, "This installation is not yet included in the staged rollout of the recommended version.";
    UpdateDowngradeRefused = "UPDATE_DOWNGRADE_REFUSED", DENIED, "The version is older than the installed one and the signed metadata does not recommend it.";
    UpdateRootIncomplete = "UPDATE_ROOT_INCOMPLETE", DENIED, "The update root metadata lacks its threshold of root signatures; collect them before publishing.";
    AdminDisabled = "ADMIN_DISABLED", NOT_FOUND, "The curator workspace is not enabled on this node; start it with `4eve serve --admin` on a workspace.";
    AdminLoopbackOnly = "ADMIN_LOOPBACK_ONLY", DENIED, "The curator workspace answers only requests made on this machine (loopback).";
    AdminSignInRequired = "ADMIN_SIGN_IN_REQUIRED", DENIED, "Sign in with a one-time code from `4eve admin code --as <identity>`.";
    AdminCodeInvalid = "ADMIN_CODE_INVALID", DENIED, "The one-time code is unknown, already used, expired or issued for another identity.";
    AdminSessionExpired = "ADMIN_SESSION_EXPIRED", DENIED, "The session ended or expired; sign in again.";
    AdminConfirmationRequired = "ADMIN_CONFIRMATION_REQUIRED", DENIED, "This action needs a fresh one-time code to confirm it.";
    AdminRequestForgery = "ADMIN_REQUEST_FORGERY", DENIED, "The request lacks the session's anti-forgery token or a same-origin Origin header.";
    AdminRateLimited = "ADMIN_RATE_LIMITED", DENIED, "Too many failed one-time codes; wait a minute before trying again.";
    WorkspaceNotFound = "WORKSPACE_NOT_FOUND", NOT_FOUND, "No 4Eve workspace or bundle exists at this path.";
    WorkspaceExists = "WORKSPACE_EXISTS", DESTINATION_EXISTS, "A workspace already exists at this path.";
    CollectionNotFound = "COLLECTION_NOT_FOUND", NOT_FOUND, "The collection does not exist.";
    CollectionExists = "COLLECTION_EXISTS", DESTINATION_EXISTS, "The collection already exists.";
    IdentityNotFound = "IDENTITY_NOT_FOUND", NOT_FOUND, "The identity does not exist.";
    IdentityExists = "IDENTITY_EXISTS", DESTINATION_EXISTS, "The identity already exists.";
    RoleRequired = "ROLE_REQUIRED", DENIED, "The actor lacks the role required for this action.";
    SeparationOfDutiesRequired = "SEPARATION_OF_DUTIES_REQUIRED", DENIED, "This decision must be made by a different authorized person.";
    InvalidState = "INVALID_STATE", CONFLICT, "The item is not in a state that permits this transition.";
    NothingToRelease = "NOTHING_TO_RELEASE", INVALID_INPUT, "No approved, publishable items exist.";
    IndexMissing = "INDEX_MISSING", NOT_FOUND, "The search index has not been built.";
    IndexStale = "INDEX_STALE", OK, "The search index was built from an older release.";
    SearchQueryInvalid = "SEARCH_QUERY_INVALID", USAGE, "The search query is invalid.";
    SearchSnapshotChanged = "SEARCH_SNAPSHOT_CHANGED", CONFLICT, "The catalog changed; restart pagination from the first page.";
    ContentUnavailable = "CONTENT_UNAVAILABLE", DENIED, "Content bytes are not available for this item and audience.";
    RangeNotSatisfiable = "RANGE_NOT_SATISFIABLE", INVALID_INPUT, "The requested byte range is invalid.";
    SourceUnreachable = "SOURCE_UNREACHABLE", INTERRUPTED, "No source could be reached; the copies there are unknown, not lost. The last verified release stays in use.";
    SourceWithheld = "SOURCE_WITHHELD", INCOMPLETE, "A source did not supply a required file (absent there, not shared or restricted).";
    SourceStale = "SOURCE_STALE", OK, "A source offers only releases older than the one in use; nothing was taken from it.";
    SourceInvalid = "SOURCE_INVALID", VERIFICATION_FAILED, "A source offered a release or file that failed authentication or its checksum; it was not used.";
    FeedNotFound = "FEED_NOT_FOUND", NOT_FOUND, "No followed collection has this name.";
    FeedExists = "FEED_EXISTS", DESTINATION_EXISTS, "This collection is already followed, or the local name is taken.";
    FeedFrozen = "FEED_FROZEN", CONFLICT, "The feed is frozen after conflicting releases; review the evidence and resolve the conflict before it syncs again.";
    FeedTrustRequired = "FEED_TRUST_REQUIRED", VERIFICATION_FAILED, "Newer releases are signed by keys the trusted reference does not list (for example after a handoff); obtain the new reference independently.";
    HttpNotAllowed = "HTTP_NOT_ALLOWED", USAGE, "Plain HTTP is refused except on this machine; use HTTPS, or --allow-http on a network you trust.";
    SharingDisabled = "SHARING_DISABLED", NOT_FOUND, "This node does not share bundles with other nodes; start it with `4eve serve --share`.";
    NodeNotInitialized = "NODE_NOT_INITIALIZED", NOT_FOUND, "This node has no identity yet; create one with `4eve node init --operator <name> --as <operator>`.";
    PeerNotFound = "PEER_NOT_FOUND", NOT_FOUND, "No peer node with this id is registered.";
    CardInvalid = "CARD_INVALID", VERIFICATION_FAILED, "The node card is malformed or its signature does not match its key.";
    InventoryInvalid = "INVENTORY_INVALID", VERIFICATION_FAILED, "A peer inventory is malformed or not signed by the key pinned for that peer; it was not used.";
    BagInvalid = "BAG_INVALID", INVALID_INPUT, "A BagIt bag is incomplete, lists files it does not hold, or uses an unsupported feature; nothing was imported.";
    OcflInvalid = "OCFL_INVALID", INVALID_INPUT, "The directory is not an OCFL storage root or object that this tool can read or extend; nothing was written.";
    FeatureUnavailable = "FEATURE_UNAVAILABLE", UNSUPPORTED, "This installation was built without the optional feature the command needs; everything else works without it.";
    QuestionInvalid = "QUESTION_INVALID", USAGE, "The question for the research assistant is empty, too long, or has unknown or out-of-range fields.";
    HarvestUnavailable = "HARVEST_UNAVAILABLE", INTERRUPTED, "The OAI-PMH repository could not be reached, was busy for too long or answered with an HTTP error; the pages saved so far are kept, and the same command continues the harvest.";
    HarvestRefused = "HARVEST_REFUSED", INVALID_INPUT, "The OAI-PMH repository answered with a protocol error (for example an unknown metadata format or an expired resumption token) or with something that is not an OAI-PMH response; it was not saved.";
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Code {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Code {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Code::parse(&text).ok_or_else(|| serde::de::Error::custom(format!("unknown code {text}")))
    }
}

/// An error with a stable code, an English diagnostic and an optional subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Error {
    pub code: Code,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
}

impl Error {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), subject: None }
    }

    pub fn with_subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    pub fn io(context: impl fmt::Display, err: &std::io::Error) -> Self {
        Self::new(Code::IoError, format!("{context}: {err}"))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.subject {
            Some(s) => write!(f, "{}: {} ({})", self.code, self.message, s),
            None => write!(f, "{}: {}", self.code, self.message),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// One observation in a verification, audit, import or restore report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub code: Code,
    pub severity: Severity,
    pub subject: String,
    pub message: String,
}

impl Finding {
    pub fn error(code: Code, subject: impl Into<String>, message: impl Into<String>) -> Self {
        Self { code, severity: Severity::Error, subject: subject.into(), message: message.into() }
    }

    pub fn warning(code: Code, subject: impl Into<String>, message: impl Into<String>) -> Self {
        Self { code, severity: Severity::Warning, subject: subject.into(), message: message.into() }
    }

    pub fn info(code: Code, subject: impl Into<String>, message: impl Into<String>) -> Self {
        Self { code, severity: Severity::Info, subject: subject.into(), message: message.into() }
    }

    pub fn from_error(err: &Error) -> Self {
        Self::error(err.code, err.subject.clone().unwrap_or_default(), err.message.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_round_trip() {
        let mut seen = std::collections::BTreeSet::new();
        for code in Code::ALL {
            assert!(seen.insert(code.as_str()), "duplicate code text {}", code.as_str());
            assert_eq!(Code::parse(code.as_str()), Some(*code));
            assert!(code.as_str().chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'));
        }
    }
}
