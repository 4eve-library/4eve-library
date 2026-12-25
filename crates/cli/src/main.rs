//! `4eve` — the 4Eve Library command-line interface and local node.

mod admin_api;
mod bundle_cmds;
mod bundle_view;
mod capacity;
mod case_cmds;
mod common;
mod demo;
mod demo_texts;
mod fixture_gen;
mod fixtures;
#[cfg(feature = "intelligence")]
mod graph_api;
#[cfg(feature = "intelligence")]
mod graph_cmds;
mod harvest_cmds;
#[cfg(feature = "intelligence")]
mod intel_cmds;
mod node_cmds;
#[cfg(feature = "intelligence")]
mod ocr_cmds;
mod package_cmds;
mod policy_cmds;
mod proposal_cmds;
mod server;
mod stewardship_cmds;
mod sync_cmds;
mod text_cmds;
mod update_cmds;
mod vectors;
mod ws_cmds;

use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    name = "4eve",
    version,
    about = "4Eve Library: read, preserve, verify and rebuild a public digital library.\nRead today. Preserve for tomorrow.",
    propagate_version = true
)]
pub struct Cli {
    /// Workspace or bundle directory (default: $FOUR_EVE_ROOT, then the current directory).
    #[arg(long, global = true)]
    pub root: Option<PathBuf>,
    /// Print machine-readable JSON on stdout. Progress and diagnostics go to stderr.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Create a new workspace (offline by default; networking is always opt-in).
    Init {
        /// Keep all network features disabled (the default).
        #[arg(long, default_value_t = true)]
        offline: bool,
        /// Create an isolated, clearly labeled demonstration workspace.
        #[arg(long)]
        demo: bool,
    },
    /// Manage local identities and roles.
    #[command(subcommand)]
    Identity(IdentityCmd),
    /// Manage collections.
    #[command(subcommand)]
    Collection(CollectionCmd),
    /// Stage an authorized import for review (never publishes).
    Import(ImportArgs),
    /// Turn library metadata (CSV, MARCXML, Dublin Core, OAI-PMH responses or a harvest folder,
    /// OPDS feeds, IIIF manifests) into a new import folder with `4eve-import.json`, to read and
    /// then stage with `4eve import`. Every edition receives the rights in --rights: rights are
    /// never inferred from a record. Nothing is downloaded.
    Convert(ConvertArgs),
    /// Save the pages of an OAI-PMH ListRecords request from a repository you are authorized to
    /// harvest, with a record of how they were obtained, for `4eve convert`. Only metadata is
    /// requested; nothing the records link to is downloaded.
    Harvest(HarvestArgs),
    /// Review staged items: list, approve, reject or hold.
    #[command(subcommand)]
    Review(ReviewCmd),
    /// Create or list signed releases.
    #[command(subcommand)]
    Release(ReleaseCmd),
    /// Multi-party approval: proposals that custodians sign before they take effect.
    #[command(subcommand)]
    Proposal(ProposalCmd),
    /// Review an exported proposal and sign it with your own key (on your own device).
    Sign {
        /// A directory written by `4eve proposal export`.
        dir: PathBuf,
        #[arg(long = "as")]
        actor: String,
        /// Write the signature here instead of <dir>/signatures/.
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Export or fingerprint trusted references.
    #[command(subcommand)]
    Trust(TrustCmd),
    /// Build the disposable search index for a collection or bundle.
    #[command(subcommand)]
    Catalog(CatalogCmd),
    /// Search a catalog offline.
    Search(SearchArgs),
    /// Print or extract an edition after checking permissions and fixity.
    Read(ReadArgs),
    /// Cite an exact edition and release (text, bibtex, ris, csl-json).
    Cite(CiteArgs),
    /// Export a collection's published bundle to fresh media (verified copy), registered as an
    /// offline copy that is due for re-verification within the collection policy's window.
    Export {
        #[arg(long)]
        collection: Option<String>,
        #[arg(long)]
        output: PathBuf,
        /// A label for the medium, for example written on it (default: the folder name).
        #[arg(long)]
        label: Option<String>,
    },
    /// Verify a bundle against a separately supplied trusted reference.
    Verify {
        path: PathBuf,
        #[arg(long)]
        trust: PathBuf,
    },
    /// Audit a bundle copy (with --trust) or a workspace collection (with --collection).
    Audit {
        path: Option<PathBuf>,
        #[arg(long)]
        trust: Option<PathBuf>,
        #[arg(long)]
        collection: Option<String>,
        /// Read every byte (always on; accepted for compatibility with documented recipes).
        #[arg(long)]
        full: bool,
    },
    /// Rebuild a collection from one or more (possibly damaged) copies into a fresh destination.
    Restore(RestoreArgs),
    /// Plan or run repairs of missing or damaged custody and bundle copies from verified copies.
    #[command(subcommand)]
    Repair(RepairCmd),
    /// Custody copies: verification age and budgeted scrubbing.
    #[command(subcommand)]
    Custody(CustodyCmd),
    /// Rights cases: correction requests, rights and privacy concerns, orders, expiry and reviews.
    #[command(subcommand)]
    Case(CaseCmd),
    /// Rights reports for curators and reviewers.
    #[command(subcommand)]
    Rights(RightsCmd),
    /// Serve a library locally over HTTP (loopback by default).
    Serve(ServeArgs),
    /// Withdraw an edition (effective immediately for serving and in the next release).
    Withdraw {
        edition: String,
        #[arg(long = "as")]
        actor: String,
        #[arg(long)]
        reason_code: String,
    },
    /// Record a public correction; the item returns to review before the next release.
    Correct {
        edition: String,
        #[arg(long)]
        field: String,
        #[arg(long)]
        value: String,
        #[arg(long)]
        summary: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// Show recent audit events (no queries or reading activity are ever recorded).
    Events {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Check the environment, the target and the independent recovery tools.
    Doctor,
    /// Ask a running node for its health (or readiness) without other tools: exit 0 when it
    /// answers 200, 10 when it cannot be reached (for container and service health checks).
    Probe {
        /// The node's address.
        #[arg(long, default_value = "http://127.0.0.1:8080")]
        url: String,
        /// Ask `/api/v1/ready` (indexes loaded, workspace readable) instead of `/api/v1/health`.
        #[arg(long)]
        ready: bool,
    },
    /// Create isolated fixtures, test identities, approvals, damaged copies and a restore.
    Demo {
        /// A new, empty directory for all demo state. Existing files are never overwritten.
        #[arg(long)]
        workdir: PathBuf,
    },
    /// Specification artifacts (error codes, public test vectors).
    #[command(subcommand)]
    Spec(SpecCmd),
    /// Application updates, publisher side: a TUF repository (keys, root signing, publish, promote).
    #[command(subcommand)]
    Dist(DistCmd),
    /// Application updates, installation side: verify a TUF repository and fetch a signed version.
    #[command(subcommand)]
    Update(UpdateCmd),
    /// Web curator workspace: one-time sign-in codes and sessions (`4eve serve --admin`).
    #[command(subcommand)]
    Admin(AdminCmd),
    /// Capacity model: replica storage, installed space, transfer and read times and costs from
    /// stated assumptions (decimal units; formulas in docs/OPERATOR.md).
    Capacity(CapacityArgs),
    /// Archival packages of a verified bundle: BagIt bags, OCFL objects and PREMIS records.
    #[command(subcommand)]
    Package(PackageCmd),
    /// Optional intelligence: the passage index behind the research assistant, built only from
    /// texts the audience may index, read and have machine-processed.
    #[command(subcommand)]
    Semantic(SemanticCmd),
    /// Ask the research assistant (optional). Answers are verbatim quotations with exact
    /// citations, or an abstention; permissions are checked before retrieval and before output.
    Ask(AskArgs),
    /// OCR and transcriptions: recognize scans into separately attributed text and OCR layers
    /// (page coordinates, confidence; optional engine), record corrected transcriptions, show
    /// their history and compare texts page by page.
    #[command(subcommand)]
    Ocr(OcrCmd),
    /// Knowledge graph (optional): works, editions, people, institutions, subjects and claims
    /// with the provenance and confidence of every edge; reviewers confirm or reject inferred edges.
    #[command(subcommand)]
    Graph(GraphCmd),
    /// Follow other collections: verified mirrors kept current from other nodes or media.
    #[command(subcommand)]
    Follow(FollowCmd),
    /// Sync followed collections (as `4eve follow sync`), optionally only from one pinned peer.
    Sync {
        /// A followed collection (local name or collection id); every one when omitted.
        #[arg(long)]
        collection: Option<String>,
        /// A pinned peer (node id or operator name): only its bundle view is used as a source.
        #[arg(long)]
        peer: Option<String>,
        /// Authenticate and report what would be fetched and removed; change nothing.
        #[arg(long)]
        dry_run: bool,
        #[arg(long, default_value_t = 4)]
        parallel: usize,
        #[arg(long, default_value_t = 2)]
        retries: u32,
        #[arg(long)]
        max_bytes: Option<u64>,
    },
    /// This node's identity: operator, declared failure domains and signed card.
    #[command(subcommand)]
    Node(NodeCmd),
    /// Other nodes whose copies this node checks, pinned by key from their cards.
    #[command(subcommand)]
    Peer(PeerCmd),
    /// Where verified copies are: checks of peers, status against copy targets, correlated loss.
    #[command(subcommand)]
    Placement(PlacementCmd),
}

#[derive(Subcommand)]
pub enum NodeCmd {
    /// Declare this node's operator and failure domains (creates its key the first time).
    Init {
        #[arg(long)]
        operator: String,
        /// A failure domain as name=value: administration, identity, billing, provider, site,
        /// power, network, update_channel or subcontractor. Repeatable; undeclared ones are unknown.
        #[arg(long = "domain")]
        domains: Vec<String>,
        /// This node's bundle view, if it shares one (https://host/bundle/v1).
        #[arg(long)]
        url: Option<String>,
        #[arg(long = "as")]
        actor: String,
    },
    /// This node's identity and declared domains.
    Show,
    /// The signed inventory peers receive from this node (`/bundle/v1/inventory`).
    Inventory,
    /// This node's signed card (or, with --contacts, a contact list with every pinned peer).
    Card {
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(long)]
        contacts: bool,
    },
}

#[derive(Subcommand)]
pub enum PeerCmd {
    /// Pin nodes from a card or contact list received through a channel you trust.
    Add {
        file: PathBuf,
        /// The node's bundle view, if the card does not name it.
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        allow_http: bool,
        #[arg(long = "as")]
        actor: String,
    },
    List,
    Remove {
        node_id: String,
        #[arg(long = "as")]
        actor: String,
    },
}

#[derive(Subcommand)]
pub enum PlacementCmd {
    /// Ask every peer for its signed inventory and read a sample of the objects it holds.
    Check {
        /// Objects read in full from each peer per collection.
        #[arg(long, default_value_t = 4)]
        sample: usize,
        /// Read every object from each peer (independently witnessed copies).
        #[arg(long)]
        full: bool,
        #[arg(long)]
        collection: Option<String>,
    },
    /// Every copy of every collection with its state, and each collection's status against its targets.
    Status {
        #[arg(long)]
        collection: Option<String>,
    },
    /// What stays recoverable if every copy sharing one declared operator, provider, site or other
    /// failure domain is lost.
    Loss {
        #[arg(long)]
        domain: Option<String>,
        #[arg(long)]
        value: Option<String>,
    },
    /// The order in which to repair or add copies across nodes: by the last verified copy, the
    /// loss after any one failure domain, missing independent placements, verification age,
    /// uniqueness and the sources left, with the next steps for each collection.
    Plan {
        #[arg(long)]
        collection: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum FollowCmd {
    /// Follow a collection with a trusted reference obtained independently of its copies.
    Add {
        /// The collection's trusted reference (trust.json or its folder).
        #[arg(long)]
        trust: PathBuf,
        /// A bundle view (`https://node.example/bundle/v1/<collection>`) or a directory such as
        /// removable media. Repeatable; every source is checked, none is trusted.
        #[arg(long = "source", required = true)]
        sources: Vec<String>,
        /// Local name: the folder `mirrors/<name>/` and the catalog name on this node.
        #[arg(long)]
        name: Option<String>,
        /// The collection to follow when the reference lists several.
        #[arg(long)]
        collection: Option<String>,
        /// Accept plain-HTTP sources beyond this machine (only on a network you trust).
        #[arg(long)]
        allow_http: bool,
        #[arg(long = "as")]
        actor: String,
        /// Fetch the newest release now.
        #[arg(long)]
        sync: bool,
        /// Largest release (bytes of its objects) this node agrees to hold for the collection.
        #[arg(long)]
        quota_bytes: Option<u64>,
    },
    /// Pause a followed collection: nothing is contacted until it is resumed; the copy stays served.
    Pause {
        name: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// Resume a paused collection.
    Resume {
        name: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// Followed collections: state, release in use, lag and last success.
    List,
    /// One followed collection in detail, with its sources and evidence.
    Show { name: String },
    /// Authenticate, fetch and switch to the newest release of one followed collection or all.
    Sync {
        name: Option<String>,
        /// Concurrent transfers (1–16).
        #[arg(long, default_value_t = 4)]
        parallel: usize,
        /// Further attempts per file and source after a transient failure.
        #[arg(long, default_value_t = 2)]
        retries: u32,
        /// Stop taking new files after this many bytes in this run; the next run continues.
        #[arg(long)]
        max_bytes: Option<u64>,
        /// Authenticate and report what would be fetched and removed; change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Replace the trusted reference (for example after a handoff); obtain it independently.
    Trust {
        name: String,
        #[arg(long)]
        trust: PathBuf,
        #[arg(long = "as")]
        actor: String,
    },
    /// Resolve a frozen collection after reviewing its evidence: accept one version (confirmed
    /// with the curators) and/or replace the trusted reference.
    Resolve {
        name: String,
        #[arg(long)]
        accept: Option<String>,
        #[arg(long)]
        trust: Option<PathBuf>,
        /// UPPER_SNAKE_CASE reason without personal data, for example CONFIRMED_WITH_CURATORS.
        #[arg(long)]
        reason_code: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// Stop following; the mirror is deleted unless --keep-copy.
    Remove {
        name: String,
        #[arg(long = "as")]
        actor: String,
        #[arg(long)]
        keep_copy: bool,
    },
}

#[derive(Subcommand)]
pub enum DistCmd {
    /// Generate an Ed25519 update key: a secret PKCS#8 file and a shareable .pub.json file.
    Keygen {
        #[arg(long)]
        output: PathBuf,
    },
    /// Create a repository whose version-1 root metadata the given secret root keys sign.
    Init {
        repo: PathBuf,
        /// A root key: a secret .pk8 file (signs now) or a holder's .pub.json (signs later). Repeatable.
        #[arg(long = "root-key", required = true)]
        root_keys: Vec<PathBuf>,
        #[arg(long, default_value_t = 1)]
        root_threshold: u64,
        #[arg(long = "targets-key", required = true)]
        targets_keys: Vec<PathBuf>,
        #[arg(long = "snapshot-key", required = true)]
        snapshot_keys: Vec<PathBuf>,
        #[arg(long = "timestamp-key", required = true)]
        timestamp_keys: Vec<PathBuf>,
        /// Root metadata expiry (RFC 3339 UTC; default 365 days from now).
        #[arg(long)]
        root_expires: Option<String>,
    },
    /// Add one root holder's signature to the newest root metadata.
    SignRoot {
        repo: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
    /// Publish a new application artifact (versions are immutable per channel and platform).
    #[command(disable_version_flag = true)]
    Publish {
        repo: PathBuf,
        #[arg(long)]
        artifact: PathBuf,
        #[arg(long)]
        version: String,
        #[arg(long, default_value = "stable")]
        channel: String,
        #[arg(long)]
        platform: String,
        /// Percentage of installations offered the version while it is recommended.
        #[arg(long, default_value_t = 100)]
        rollout_percent: u8,
        /// Recommend this version for its channel and platform.
        #[arg(long)]
        recommend: bool,
        /// Targets, snapshot and timestamp keys (secret .pk8 files). Repeatable.
        #[arg(long = "key", required = true)]
        keys: Vec<PathBuf>,
        #[command(flatten)]
        expiry: ExpiryArgs,
    },
    /// Recommend a published version; promoting an older one is the trusted rollback procedure.
    #[command(disable_version_flag = true)]
    Promote {
        repo: PathBuf,
        #[arg(long)]
        version: String,
        #[arg(long, default_value = "stable")]
        channel: String,
        #[arg(long)]
        platform: String,
        #[arg(long, default_value_t = 100)]
        rollout_percent: u8,
        #[arg(long = "key", required = true)]
        keys: Vec<PathBuf>,
        #[command(flatten)]
        expiry: ExpiryArgs,
    },
    /// Withdraw a defective or compromised version from the signed targets and delete its file
    /// (the recommended version cannot be retracted; promote another one first).
    #[command(disable_version_flag = true)]
    Retract {
        repo: PathBuf,
        #[arg(long)]
        version: String,
        #[arg(long, default_value = "stable")]
        channel: String,
        #[arg(long)]
        platform: String,
        #[arg(long = "key", required = true)]
        keys: Vec<PathBuf>,
        #[command(flatten)]
        expiry: ExpiryArgs,
    },
    /// Show root signatures, metadata versions and published targets.
    Status { repo: PathBuf },
    /// Draft the next root version: replace the keys of any role (rotation, a lost or compromised
    /// key), change the root threshold or extend the root's expiry. Holders of the current and of
    /// the next root keys then sign it with `sign-root`.
    Rotate {
        repo: PathBuf,
        /// Replacement root keys (.pk8 or .pub.json); omit to keep the current ones. Repeatable.
        #[arg(long = "root-key")]
        root_keys: Vec<PathBuf>,
        #[arg(long)]
        root_threshold: Option<u64>,
        #[arg(long = "targets-key")]
        targets_keys: Vec<PathBuf>,
        #[arg(long = "snapshot-key")]
        snapshot_keys: Vec<PathBuf>,
        #[arg(long = "timestamp-key")]
        timestamp_keys: Vec<PathBuf>,
        /// Expiry of the new root version (RFC 3339 UTC; default 365 days from now).
        #[arg(long)]
        root_expires: Option<String>,
    },
    /// Re-sign without changing targets: the timestamp alone (routine renewal, timestamp key) or
    /// every role (targets, snapshot and timestamp keys; required after a rotation changed them).
    Refresh {
        repo: PathBuf,
        #[arg(long = "key", required = true)]
        keys: Vec<PathBuf>,
        #[command(flatten)]
        expiry: ExpiryArgs,
    },
}

#[derive(Args)]
pub struct ExpiryArgs {
    /// Targets metadata expiry (RFC 3339 UTC; default 180 days).
    #[arg(long)]
    pub targets_expires: Option<String>,
    /// Snapshot metadata expiry (default 90 days).
    #[arg(long)]
    pub snapshot_expires: Option<String>,
    /// Timestamp metadata expiry (default 30 days); clients refuse a repository after it, so
    /// renew it routinely with `4eve dist refresh --key <timestamp key>`.
    #[arg(long)]
    pub timestamp_expires: Option<String>,
}

#[derive(Subcommand)]
pub enum UpdateCmd {
    /// Verify the repository and report what this installation should do.
    Check(UpdateArgs),
    /// Verify and write a signed version (the recommended one by default).
    #[command(disable_version_flag = true)]
    Fetch {
        #[command(flatten)]
        args: UpdateArgs,
        /// A new file for the verified artifact.
        #[arg(long)]
        output: PathBuf,
        /// A specific published version instead of the recommended one.
        #[arg(long)]
        version: Option<String>,
        /// Accept a version older than the installed one that the metadata does not recommend.
        #[arg(long)]
        allow_downgrade: bool,
    },
}

#[derive(Args)]
pub struct UpdateArgs {
    /// Update repository: an https:// address, or a directory or file:// URL, for example on
    /// removable media.
    #[arg(long)]
    pub repo: String,
    /// Accept a plain-HTTP repository address beyond this machine (only on a network you trust).
    #[arg(long)]
    pub allow_http: bool,
    /// Root metadata obtained separately from the repository (installer, paper fingerprint).
    #[arg(long)]
    pub trusted_root: PathBuf,
    /// Update state directory (default: <workspace>/state/updates).
    #[arg(long)]
    pub state: Option<PathBuf>,
    #[arg(long, default_value = "stable")]
    pub channel: String,
    /// Platform (default: this machine, for example windows-x86_64).
    #[arg(long)]
    pub platform: Option<String>,
    /// Installed version (default: this program's version).
    #[arg(long)]
    pub installed: Option<String>,
    /// Do not enforce metadata expiry (long-offline sites only; disables freeze protection).
    #[arg(long)]
    pub allow_expired: bool,
}

#[derive(Subcommand)]
pub enum IdentityCmd {
    /// Create a local identity with an Ed25519 key.
    Create {
        name: String,
        #[arg(long = "role", required = true)]
        roles: Vec<String>,
    },
    List,
    /// Print the capability matrix: which role may do what, and in which scope.
    Capabilities,
    /// Register a custodian whose secret key stays on their own device (public key only).
    Import {
        name: String,
        /// The custodian's Ed25519 public key (64 hex characters).
        #[arg(long, conflicts_with = "from", required_unless_present = "from")]
        public_key: Option<String>,
        /// A public identity file written by `4eve identity export` on the custodian's device.
        #[arg(long)]
        from: Option<PathBuf>,
        /// Roles granted in this workspace (never taken from the file).
        #[arg(long = "role", required = true)]
        roles: Vec<String>,
    },
    /// Write the public part of an identity (never the secret key) for another workspace.
    Export {
        name: String,
        #[arg(long)]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum ProposalCmd {
    /// List signing proposals (releases, custodian changes, delegations).
    List {
        #[arg(long)]
        collection: Option<String>,
        /// open, published, stale or discarded (repeatable; default: all).
        #[arg(long = "state")]
        states: Vec<String>,
    },
    /// Show what a proposal would publish, who signed and what is still needed.
    Show { id: String },
    /// Sign with a key held in this workspace; publishes when the threshold rule is met.
    Sign {
        id: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// Attach detached signatures made on custodians' own devices (`4eve sign`).
    Attach {
        id: String,
        /// A signature file (repeatable).
        #[arg(long = "signature")]
        signatures: Vec<PathBuf>,
        /// An exported proposal directory whose signatures/ holds returned signatures.
        #[arg(long)]
        from: Option<PathBuf>,
    },
    /// Export a proposal for review and signing on a custodian's own device.
    Export {
        id: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Discard an open or stale proposal.
    Discard {
        id: String,
        #[arg(long = "as")]
        actor: String,
        #[arg(long)]
        reason: String,
    },
}

#[derive(Subcommand)]
pub enum CaseCmd {
    /// Open a case about an edition, work or file, from flags or from a reader's report file.
    Open {
        #[arg(long)]
        collection: String,
        /// Edition, work or file identifier (taken from --from-report when given).
        #[arg(long)]
        target: Option<String>,
        /// correction, rights, privacy, order or expiry.
        #[arg(long)]
        kind: Option<String>,
        /// Private description of the concern.
        #[arg(long)]
        summary: Option<String>,
        /// Private contact or reference of the reporter; erased by `case redact`.
        #[arg(long)]
        reporter: Option<String>,
        /// Private evidence file (repeatable); kept in the workspace and never exported.
        #[arg(long = "evidence")]
        evidence: Vec<PathBuf>,
        /// A report file saved from the web reader (4eve.case-report/1).
        #[arg(long)]
        from_report: Option<PathBuf>,
        /// Restrict the target at once (nothing is served or listed) while the case is open.
        #[arg(long)]
        interim: bool,
        #[arg(long = "as")]
        actor: String,
    },
    List {
        #[arg(long)]
        collection: String,
        #[arg(long = "state")]
        states: Vec<String>,
    },
    /// The full (private) case file.
    Show { case: String },
    /// Record a reasoned decision; a review (appeal) needs a different reviewer.
    Decide {
        case: String,
        /// upheld, partially-upheld or rejected.
        #[arg(long)]
        outcome: String,
        /// none, withdraw, correct or reinstate (reinstate: reviews of a withdrawal only).
        #[arg(long, default_value = "none")]
        action: String,
        /// Public reason shown to the reporter. Do not include personal data.
        #[arg(long)]
        reason: String,
        /// Private note for the case file.
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        field: Option<String>,
        #[arg(long)]
        value: Option<String>,
        /// Public correction summary (action correct).
        #[arg(long)]
        summary: Option<String>,
        #[arg(long = "as")]
        actor: String,
    },
    /// Record a request for review of the first decision, from flags or a review request file.
    Appeal {
        case: Option<String>,
        #[arg(long)]
        grounds: Option<String>,
        #[arg(long)]
        from_report: Option<PathBuf>,
        /// Restrict the target again while the review is pending.
        #[arg(long)]
        interim: bool,
        #[arg(long = "as")]
        actor: String,
    },
    /// Record that a participating partner (node or operator) was notified.
    Notify {
        case: String,
        /// A name for the partner, or a pinned peer's node id (`ed25519:…`): a peer acknowledges on
        /// its own once `placement check` finds a release carrying the outcome in its signed inventory.
        #[arg(long)]
        partner: String,
        #[arg(long)]
        channel: Option<String>,
        #[arg(long = "as")]
        actor: String,
    },
    /// Record a partner's acknowledgment (pinned peers acknowledge through their signed inventories).
    Ack {
        case: String,
        #[arg(long)]
        partner: String,
        #[arg(long = "as")]
        actor: String,
    },
    Close {
        case: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// Erase the private data of a closed case (summary, reporter, evidence, grounds, notes).
    Redact {
        case: String,
        #[arg(long = "as")]
        actor: String,
    },
}

#[derive(Subcommand)]
pub enum RightsCmd {
    /// Grants that have expired or expire soon, soonest first.
    Expiring {
        #[arg(long)]
        collection: Option<String>,
        #[arg(long, default_value_t = 30)]
        within_days: u32,
    },
}

#[derive(Subcommand)]
pub enum RepairCmd {
    /// Show damaged or missing copies, the verified source for each, the ranking and the space needed. Writes nothing.
    Plan(RepairArgs),
    /// Reserve space, quarantine damaged bytes, write verified copies, re-read them and record the result.
    Run(RepairArgs),
}

#[derive(Args)]
pub struct RepairArgs {
    #[arg(long)]
    pub collection: String,
    /// Another copy of the bundle (for example exported media) to take verified bytes from. Repeatable.
    #[arg(long = "source")]
    pub sources: Vec<PathBuf>,
    /// Also repair custody copies held only for withdrawn or rejected items (an explicit retention decision).
    #[arg(long)]
    pub include_withdrawn: bool,
    /// Identity carrying out the repair (a curator of the collection or an operator). Required for `run`.
    #[arg(long = "as")]
    pub actor: Option<String>,
    #[arg(long, hide = true)]
    pub test_available_bytes: Option<u64>,
}

#[derive(Subcommand)]
pub enum CustodyCmd {
    /// Verification age of the custody copies (reads no bytes).
    Status {
        /// Window for a full read (default: the strictest online verification window among the
        /// collections' published policies, 90 days when none is set).
        #[arg(long)]
        max_age_days: Option<u32>,
    },
    /// Re-read custody copies, least recently verified first, within an I/O budget.
    Scrub {
        /// A copy is due when it was never read or its last full read is older than this
        /// (default: the strictest online verification window of the collections' policies).
        #[arg(long)]
        max_age_days: Option<u32>,
        #[arg(long)]
        max_objects: Option<u64>,
        #[arg(long)]
        max_bytes: Option<u64>,
        /// Read every copy, not only those that are due.
        #[arg(long)]
        all: bool,
    },
    /// Offline copies on removable media: list them, verify one, or declare one lost.
    #[command(subcommand)]
    Media(MediaCmd),
}

#[derive(Subcommand)]
pub enum MediaCmd {
    /// Offline copies with their state and next due date (an unreachable medium is unknown, not lost).
    List {
        #[arg(long)]
        collection: Option<String>,
    },
    /// Read a medium in full against the collection's trust and record the result.
    Verify {
        /// Media id or label.
        media: String,
        /// Where the medium is mounted now, if not where it was written.
        #[arg(long)]
        path: Option<PathBuf>,
    },
    /// Record a documented determination that a medium is lost; verifying it again reverses it.
    Lost {
        /// Media id or label.
        media: String,
        /// UPPER_SNAKE_CASE reason without personal data, for example MEDIA_DESTROYED.
        #[arg(long)]
        reason_code: String,
        #[arg(long = "as")]
        actor: String,
    },
}

#[derive(Subcommand)]
pub enum CollectionCmd {
    Create {
        slug: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long = "language")]
        languages: Vec<String>,
        #[arg(long = "curator", required = true)]
        curators: Vec<String>,
        /// Rights reviewers assigned to this collection (default: any rights reviewer of the workspace).
        #[arg(long = "reviewer")]
        reviewers: Vec<String>,
        /// Require approval by someone other than the importer.
        #[arg(long)]
        separation_of_duties: bool,
        #[arg(long)]
        succession: Option<String>,
        /// Distinct curator signatures required for releases and other high-impact changes
        /// (for example 3 with five curators held by different people and institutions).
        #[arg(long, default_value_t = 1)]
        threshold: u32,
    },
    List,
    /// Set the editorial selections shown on the home page (published with the next release).
    Feature {
        collection: String,
        /// Edition ids in display order; repeat the flag. Omit to clear the selections.
        #[arg(long = "edition")]
        editions: Vec<String>,
        #[arg(long = "as")]
        actor: String,
    },
    /// Replace the collection's assigned rights reviewers (omit --reviewer to allow any rights reviewer).
    Reviewers {
        collection: String,
        #[arg(long = "reviewer")]
        reviewers: Vec<String>,
        #[arg(long = "as")]
        actor: String,
    },
    /// Planned handoff: the outgoing and incoming curators co-sign a transition release.
    Handoff {
        collection: String,
        /// The incoming curator (an identity with the curator role whose key is in this workspace).
        #[arg(long)]
        to: String,
        /// The outgoing curator.
        #[arg(long = "as")]
        actor: String,
    },
    /// Revoke a lost or compromised curator key; a different curator acts and signs a fresh release.
    Revoke {
        collection: String,
        /// The curator (current or retired) whose key is revoked.
        #[arg(long)]
        curator: String,
        /// UPPER_SNAKE_CASE reason without personal data, for example KEY_COMPROMISED.
        #[arg(long)]
        reason_code: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// Continue a collection whose signing authority is unavailable, as a new linked successor.
    Succeed {
        /// Slug of the new successor collection.
        slug: String,
        /// A copy of the predecessor's bundle (for example exported media).
        #[arg(long)]
        from: PathBuf,
        /// The predecessor's trusted reference, obtained independently of the copy.
        #[arg(long)]
        trust: PathBuf,
        #[arg(long)]
        title: String,
        #[arg(long)]
        description: Option<String>,
        #[arg(long = "language")]
        languages: Vec<String>,
        #[arg(long = "curator", required = true)]
        curators: Vec<String>,
        #[arg(long = "reviewer")]
        reviewers: Vec<String>,
        #[arg(long)]
        separation_of_duties: bool,
        /// Succession rules of the new collection.
        #[arg(long)]
        succession: Option<String>,
        /// Distinct curator signatures required by the successor collection.
        #[arg(long, default_value_t = 1)]
        threshold: u32,
        /// Public statement: who continues the collection, why, and under which authority.
        #[arg(long)]
        statement: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// Add or retire custodians, or change the signing threshold, through a transition release.
    Custodians {
        collection: String,
        /// An incoming custodian (repeatable); each must sign the transition.
        #[arg(long = "add")]
        add: Vec<String>,
        /// A custodian to retire (repeatable); their key stays valid for earlier releases.
        #[arg(long = "remove")]
        remove: Vec<String>,
        /// The threshold after the change.
        #[arg(long)]
        threshold: Option<u32>,
        #[arg(long = "as")]
        actor: String,
    },
    /// Propose delegating routine publishing to a publisher identity until a deadline.
    Delegate {
        collection: String,
        /// A publisher identity (not a custodian of this collection).
        #[arg(long)]
        to: String,
        /// End of the delegation (RFC 3339 UTC, at most 366 days ahead).
        #[arg(long)]
        until: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// Revoke a delegate's authority at once.
    Undelegate {
        collection: String,
        #[arg(long)]
        publisher: String,
        /// UPPER_SNAKE_CASE reason without personal data, for example KEY_COMPROMISED.
        #[arg(long)]
        reason_code: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// List the collection's publishing delegations and their status.
    Delegations {
        collection: String,
    },
    /// Show the collection's settings and preservation targets, or save a draft of changes.
    /// A draft takes effect when a release signed under the collection's rule publishes it.
    Policy(PolicyArgs),
}

#[derive(Args)]
pub struct PolicyArgs {
    pub collection: String,
    /// Public description (an empty value clears it).
    #[arg(long)]
    pub description: Option<String>,
    /// Languages of the collection (repeatable; replaces the current list).
    #[arg(long = "language")]
    pub languages: Vec<String>,
    /// Public succession rules (an empty value clears them).
    #[arg(long)]
    pub succession: Option<String>,
    /// Require approval by someone other than the importer (true or false).
    #[arg(long)]
    pub separation_of_duties: Option<bool>,
    /// Start the preservation targets from a pilot class: standard or priority.
    #[arg(long)]
    pub class: Option<String>,
    /// Complete copies to keep.
    #[arg(long)]
    pub copies: Option<u32>,
    /// Independent operators holding the copies.
    #[arg(long)]
    pub operators: Option<u32>,
    /// Distinct sites (0 clears the requirement).
    #[arg(long)]
    pub sites: Option<u32>,
    /// At most this many copies with one operator (0 clears the limit).
    #[arg(long)]
    pub max_copies_per_operator: Option<u32>,
    /// Copies kept offline, at least.
    #[arg(long)]
    pub offline_copies: Option<u32>,
    /// Copies normally available online (0 clears the target).
    #[arg(long)]
    pub online_copies: Option<u32>,
    /// Days within which every online copy is read in full.
    #[arg(long)]
    pub verify_online_days: Option<u32>,
    /// Days within which every offline copy is read in full.
    #[arg(long)]
    pub verify_offline_days: Option<u32>,
    /// Discard the draft.
    #[arg(long)]
    pub discard: bool,
    /// The curator saving or discarding the draft (not needed to show the policy).
    #[arg(long = "as")]
    pub actor: Option<String>,
}

#[derive(Args)]
pub struct ImportArgs {
    pub path: PathBuf,
    #[arg(long)]
    pub collection: String,
    /// Stage for review (required: imports are never published directly).
    #[arg(long, required = true)]
    pub stage: bool,
    #[arg(long = "as")]
    pub actor: String,
    /// Treat PATH as a legacy prototype inventory with this separately trusted SHA-256.
    #[arg(long)]
    pub legacy_digest: Option<String>,
}

#[derive(Args)]
pub struct ConvertArgs {
    /// The export to read: a CSV file, MARCXML, Dublin Core XML, a saved OAI-PMH response (or a
    /// folder saved by `4eve harvest`), an OPDS catalog feed (OPDS 1 Atom or OPDS 2 JSON) or a
    /// IIIF Presentation 2 or 3 manifest.
    pub input: PathBuf,
    /// csv, marcxml, dc, oai-pmh, opds or iiif.
    #[arg(long = "from")]
    pub format: String,
    /// The rights every edition receives: a JSON object like an edition's `rights` in
    /// 4eve-import.json (basis, statement, license, attribution, grants).
    #[arg(long)]
    pub rights: PathBuf,
    /// The source's name, recorded with every item.
    #[arg(long)]
    pub source_name: String,
    /// The terms under which the source supplied the records and files.
    #[arg(long)]
    pub source_terms: String,
    /// How the export was obtained (for example "OAI-PMH ListRecords of 1 September 2026").
    #[arg(long)]
    pub provenance: Option<String>,
    /// Where file references are resolved (default: the input's folder). For a IIIF manifest, the
    /// folder of its page images: PNG or JPEG, one per canvas, in name order.
    #[arg(long)]
    pub files: Option<PathBuf>,
    /// A new folder for the converted import.
    #[arg(long)]
    pub output: PathBuf,
}

#[derive(Args)]
pub struct HarvestArgs {
    /// The repository's OAI-PMH base URL (https://, or http:// on this machine), without a query.
    pub endpoint: String,
    /// The metadata format to request: oai_dc, or the repository's MARCXML prefix (often marc21 or marcxml).
    #[arg(long, default_value = "oai_dc")]
    pub metadata_prefix: String,
    /// Only records in this set.
    #[arg(long)]
    pub set: Option<String>,
    /// Only records created, changed or deleted on or after this date (YYYY-MM-DD or YYYY-MM-DDThh:mm:ssZ).
    #[arg(long)]
    pub since: Option<String>,
    /// Only records created, changed or deleted on or before this date.
    #[arg(long)]
    pub until: Option<String>,
    /// Stop after this many pages; the same command continues the harvest later.
    #[arg(long, default_value_t = 100)]
    pub max_pages: u32,
    /// Seconds to wait between requests, to spare the repository.
    #[arg(long, default_value_t = 1.0)]
    pub pause: f64,
    /// Allow plain HTTP to another machine (only on a network you trust).
    #[arg(long)]
    pub allow_http: bool,
    /// A new folder, or the folder of an unfinished harvest of the same request to continue it.
    #[arg(long)]
    pub output: PathBuf,
}

#[derive(Subcommand)]
pub enum ReviewCmd {
    List {
        #[arg(long)]
        collection: String,
        #[arg(long = "state")]
        states: Vec<String>,
    },
    Approve(DecisionArgs),
    Reject(DecisionArgs),
    Hold(DecisionArgs),
    /// Compare an item's description with its likely matches (same bytes, a shared identifier
    /// or the same title), field by field.
    Compare {
        item: String,
    },
    /// List an edition under the work of another edition of the collection; both descriptions,
    /// files and rights stay as recorded. Undo with `review ungroup`.
    Group {
        item: String,
        /// The edition (or item) whose work to join.
        #[arg(long)]
        with: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// Undo a grouping: the edition returns to the work it was imported under.
    Ungroup {
        item: String,
        #[arg(long = "as")]
        actor: String,
    },
}

#[derive(Args)]
pub struct DecisionArgs {
    #[arg(required = true)]
    pub items: Vec<String>,
    #[arg(long = "as")]
    pub actor: String,
    #[arg(long)]
    pub reason: String,
}

#[derive(Subcommand)]
pub enum ReleaseCmd {
    Create {
        #[arg(long)]
        collection: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// Show what `release create` would publish now, compared with the latest release, without
    /// changing anything: editions added, changed and removed, policy changes, and who signs.
    Preview {
        #[arg(long)]
        collection: String,
        #[arg(long = "as")]
        actor: String,
    },
    List {
        #[arg(long)]
        collection: String,
    },
}

#[derive(Subcommand)]
pub enum TrustCmd {
    Export {
        #[arg(long)]
        collection: String,
        #[arg(long)]
        output: PathBuf,
    },
    Fingerprint {
        path: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum CatalogCmd {
    Build {
        #[arg(long)]
        collection: Option<String>,
        #[arg(long)]
        trust: Option<PathBuf>,
        #[arg(long, default_value = "public")]
        audience: String,
        #[arg(long)]
        purpose: Option<String>,
        #[arg(long, hide = true)]
        test_interrupt_after: Option<usize>,
    },
}

#[derive(Args)]
pub struct SearchArgs {
    pub query: Option<String>,
    #[arg(long)]
    pub collection: Option<String>,
    #[arg(long)]
    pub trust: Option<PathBuf>,
    #[arg(long = "lang")]
    pub languages: Vec<String>,
    #[arg(long = "format")]
    pub formats: Vec<String>,
    /// Year or range, e.g. 1884 or 1880..1900.
    #[arg(long)]
    pub year: Option<String>,
    #[arg(long, default_value = "relevance")]
    pub sort: String,
    #[arg(long)]
    pub readable: bool,
    #[arg(long)]
    pub page_size: Option<usize>,
    #[arg(long)]
    pub cursor: Option<String>,
    #[arg(long, default_value = "public")]
    pub audience: String,
}

#[derive(Args)]
pub struct ReadArgs {
    pub edition: String,
    #[arg(long)]
    pub collection: Option<String>,
    #[arg(long)]
    pub trust: Option<PathBuf>,
    /// Purpose for permission checks (default: workspace setting or `reading`).
    #[arg(long)]
    pub purpose: Option<String>,
    #[arg(long)]
    pub territory: Option<String>,
    /// Write the exact verified bytes to this new file instead of printing text.
    #[arg(long)]
    pub output: Option<PathBuf>,
    /// Read this file of the edition (for example a text a correction replaced) instead of the
    /// first permitted one in reading order.
    #[arg(long)]
    pub artifact: Option<String>,
}

#[derive(Args)]
pub struct CiteArgs {
    pub edition: String,
    #[arg(long, default_value = "text")]
    pub format: String,
    #[arg(long)]
    pub locator: Option<String>,
    #[arg(long)]
    pub collection: Option<String>,
    #[arg(long)]
    pub trust: Option<PathBuf>,
}

#[derive(Args)]
pub struct RestoreArgs {
    #[arg(long = "source", required_unless_present = "discard_staging")]
    pub sources: Vec<PathBuf>,
    #[arg(long, required_unless_present = "discard_staging")]
    pub trust: Option<PathBuf>,
    #[arg(long)]
    pub output: PathBuf,
    #[arg(long)]
    pub collection: Option<String>,
    /// Produce a clearly labeled partial copy when some items have no valid copy.
    #[arg(long)]
    pub salvage: bool,
    /// Continue an interrupted restore.
    #[arg(long)]
    pub resume: bool,
    /// Roll back an interrupted restore by deleting its staging directory.
    #[arg(long)]
    pub discard_staging: bool,
    #[arg(long, hide = true)]
    pub test_interrupt_after: Option<usize>,
    #[arg(long, hide = true)]
    pub test_available_bytes: Option<u64>,
}

#[derive(Args)]
pub struct ServeArgs {
    #[arg(long, default_value = "127.0.0.1:8080")]
    pub listen: String,
    #[arg(long)]
    pub collection: Option<String>,
    #[arg(long)]
    pub trust: Option<PathBuf>,
    /// Directory with the built web interface (apps/web/out).
    #[arg(long)]
    pub web: Option<PathBuf>,
    #[arg(long)]
    pub purpose: Option<String>,
    #[arg(long)]
    pub territory: Option<String>,
    /// Allow binding to a non-loopback address (explicit remote access).
    #[arg(long)]
    pub allow_remote: bool,
    /// Enable the web curator workspace (`/api/v1/admin`, sign-in with `4eve admin code`). It
    /// answers only requests made on this machine, even with --allow-remote.
    #[arg(long)]
    pub admin: bool,
    /// Seconds after a one-time code during which critical actions need no new code (0: every
    /// critical action needs its own code).
    #[arg(long, default_value_t = 300)]
    pub admin_confirm_window: u32,
    /// Share published and followed collections with other nodes through the read-only bundle
    /// view (`/bundle/v1`). Only what an export would contain is served.
    #[arg(long)]
    pub share: bool,
    /// Sync followed collections every this many seconds while serving (0: only on demand).
    #[arg(long, default_value_t = 0)]
    pub follow_interval: u64,
    /// Also answer to this host name, as browsers send it in the Host header: a reverse proxy's
    /// public name (`library.example.org`) or a published port (`127.0.0.1:8081`). Repeatable.
    /// Other names are refused (DNS-rebinding guard).
    #[arg(long = "host-name", value_name = "HOST[:PORT]")]
    pub host_names: Vec<String>,
    /// Offer the research assistant (optional intelligence): build the public passage index of
    /// each catalog when missing or stale and answer POST /api/v1/catalogs/{c}/ask.
    #[arg(long)]
    pub assistant: bool,
    /// Offer the knowledge graph of each catalog for the public audience (optional
    /// intelligence): GET /api/v1/catalogs/{c}/graph, built from what the public may see and
    /// rebuilt when releases, restrictions or reviewers' decisions change.
    #[arg(long)]
    pub graph: bool,
    /// Stop when standard input reaches its end: for a program that runs the node as its child
    /// (the desktop app), so the node never outlives it, however that program ends.
    #[arg(long)]
    pub stop_with_stdin: bool,
}

#[derive(Args)]
pub struct CapacityArgs {
    /// Unique original bytes, decimal units (500TB, 1.6PB); or give --files and --average.
    #[arg(long, conflicts_with_all = ["files", "average"])]
    pub unique: Option<String>,
    /// Number of files (with --average).
    #[arg(long, requires = "average")]
    pub files: Option<f64>,
    /// Average file size, decimal units (5MB).
    #[arg(long, requires = "files")]
    pub average: Option<String>,
    /// SHARE:COPIES of the bytes, repeatable; shares add up to 100% (default 100%:3).
    #[arg(long = "tier", value_name = "SHARE:COPIES")]
    pub tiers: Vec<String>,
    /// Installed space kept free, percent.
    #[arg(long, default_value_t = 20.0)]
    pub free_percent: f64,
    /// Nominal link speed in bits per second.
    #[arg(long, default_value_t = 1e9)]
    pub link_bps: f64,
    /// Observed link utilization, percent.
    #[arg(long, default_value_t = 70.0)]
    pub utilization_percent: f64,
    /// Independent network paths used at once.
    #[arg(long, default_value_t = 1.0)]
    pub paths: f64,
    /// Share of transfers that fail and are repeated, percent.
    #[arg(long, default_value_t = 0.0)]
    pub failed_percent: f64,
    /// Sustained read rate of one copy, decimal units per second.
    #[arg(long, default_value = "200MB")]
    pub read_rate: String,
    /// Days in which every copy is read in full once (scrubbing).
    #[arg(long, default_value_t = 90.0)]
    pub scrub_days: f64,
    /// Capacity committed by agreements, decimal units.
    #[arg(long)]
    pub committed: Option<String>,
    /// Opportunistic volunteer capacity (reported, never counted toward the target).
    #[arg(long)]
    pub volunteer: Option<String>,
    /// A cost assumption NAME=RATE, repeatable: storage_tb_month, replica_tb_month, egress_tb, or
    /// any other name for a fixed monthly amount (staff, audit, rights review).
    #[arg(long = "cost", value_name = "NAME=RATE")]
    pub costs: Vec<String>,
}

#[derive(Subcommand)]
pub enum PackageCmd {
    /// Wrap a verified bundle as a BagIt 1.0 bag: the bundle is the payload, with SHA-256 and
    /// SHA-512 manifests and a PREMIS record in metadata/premis.xml.
    Bagit {
        bundle: PathBuf,
        #[arg(long)]
        trust: PathBuf,
        /// A new directory for the bag.
        #[arg(long)]
        output: PathBuf,
    },
    /// Add a verified bundle as the next version of its collection's object in an OCFL 1.1
    /// storage root (created when absent; hash-and-id n-tuple layout, extension 0003). An unchanged bundle adds nothing.
    Ocfl {
        bundle: PathBuf,
        #[arg(long)]
        trust: PathBuf,
        #[arg(long)]
        storage_root: PathBuf,
        /// Object identifier (default: urn:4eve:collection:<collection id>).
        #[arg(long)]
        object_id: Option<String>,
    },
    /// Write a PREMIS 3.0 record (XML) of a verified bundle: objects with fixity and the events
    /// the bundle establishes (publication, withdrawals, this verification).
    Premis {
        bundle: PathBuf,
        #[arg(long)]
        trust: PathBuf,
        /// A new file.
        #[arg(long)]
        output: PathBuf,
    },
    /// Copy a version of an OCFL object out to a new directory, checking every file's SHA-512.
    Checkout {
        #[arg(long)]
        storage_root: PathBuf,
        #[arg(long)]
        object_id: String,
        /// The OCFL version, for example v1 (default: the head version).
        #[arg(long, value_name = "VN")]
        object_version: Option<String>,
        #[arg(long)]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum GraphCmd {
    /// Export the knowledge graph of the active release for an audience: JSON (4eve.graph/1),
    /// GraphML or Graphviz DOT. Reviewers' decisions apply; rejected edges are left out.
    Export {
        #[command(flatten)]
        scope: GraphScope,
        #[arg(long, default_value = "json")]
        format: String,
        /// A new file (default: standard output).
        #[arg(long)]
        output: Option<PathBuf>,
        /// Keep inferred edges reviewers rejected, marked as rejected.
        #[arg(long)]
        with_rejected: bool,
    },
    /// List inferred edges with their evidence, method, confidence and decision.
    Pending {
        #[command(flatten)]
        scope: GraphScope,
        /// unreviewed, confirmed, rejected or all.
        #[arg(long, default_value = "unreviewed")]
        status: String,
    },
    /// Confirm or reject an inferred edge, or reverse the decision on it (--clear).
    #[command(group(clap::ArgGroup::new("decision").required(true).args(["confirm", "reject", "clear"])))]
    Review {
        edge: String,
        #[arg(long)]
        confirm: bool,
        #[arg(long)]
        reject: bool,
        #[arg(long)]
        clear: bool,
        /// Why (public within the workspace's event log).
        #[arg(long)]
        reason: String,
        #[arg(long = "as")]
        actor: String,
        #[command(flatten)]
        scope: GraphScope,
    },
}

/// Which release and audience a knowledge graph describes.
#[derive(Args, Clone)]
pub struct GraphScope {
    #[arg(long)]
    pub collection: Option<String>,
    /// Trusted reference for a bare bundle.
    #[arg(long)]
    pub trust: Option<PathBuf>,
    #[arg(long, default_value = "public")]
    pub audience: String,
    #[arg(long)]
    pub purpose: Option<String>,
}

/// Where and for whom the research assistant works.
#[derive(Args, Clone)]
pub struct AssistScope {
    #[arg(long)]
    pub collection: Option<String>,
    /// Trusted reference for a bare bundle.
    #[arg(long)]
    pub trust: Option<PathBuf>,
    #[arg(long, default_value = "public")]
    pub audience: String,
    #[arg(long)]
    pub purpose: Option<String>,
    #[arg(long)]
    pub territory: Option<String>,
    /// Passages retrieved per question.
    #[arg(long, default_value_t = 8)]
    pub k: usize,
    /// Quotations at most in an answer.
    #[arg(long, default_value_t = 3)]
    pub max_quotes: usize,
}

#[derive(Args)]
pub struct AskArgs {
    pub question: String,
    /// Answer only from these editions or works (id or exact title), repeatable.
    #[arg(long = "source")]
    pub sources: Vec<String>,
    #[command(flatten)]
    pub scope: AssistScope,
}

#[derive(Subcommand)]
pub enum OcrCmd {
    /// Write a copy of an import directory in which every scan (an original image without OCR)
    /// gains its recognized text and an OCR layer, derived from it and attributed to the engine
    /// (optional feature `intelligence`).
    Prepare(OcrPrepareArgs),
    /// Record a corrected transcription: a new text derived from the one it corrects and
    /// attributed to you. The scan and earlier texts are kept; the edition returns to review.
    Correct {
        /// Edition (or item) id.
        edition: String,
        /// The corrected text, UTF-8.
        #[arg(long)]
        file: PathBuf,
        /// The file corrected (artifact id); by default the text a reader opens first, else the scan.
        #[arg(long)]
        corrects: Option<String>,
        /// Public note saying what was corrected (published with the edition; no personal data).
        #[arg(long)]
        note: String,
        #[arg(long = "as")]
        actor: String,
    },
    /// An edition's files in derivation order (scan, OCR, transcriptions, corrections) with the
    /// changes each text makes to the one it derives from.
    History {
        /// Edition (or item) id.
        edition: String,
    },
    /// Compare two texts of an edition page by page and word by word; by default the text
    /// opened first with the text it derives from (or the machine OCR of the same scan).
    Compare {
        /// Edition (or item) id.
        edition: String,
        /// Artifact id of the earlier text.
        #[arg(long)]
        from: Option<String>,
        /// Artifact id of the later text.
        #[arg(long)]
        to: Option<String>,
    },
}

#[derive(Args)]
pub struct OcrPrepareArgs {
    /// An import directory (with 4eve-import.json); it is not changed.
    pub dir: PathBuf,
    /// A new directory for the result.
    #[arg(long)]
    pub output: PathBuf,
    /// Languages to recognize (BCP 47, repeatable); default: each edition's language.
    #[arg(long = "language")]
    pub languages: Vec<String>,
    /// The Tesseract binary that recognizes the scans locally.
    #[arg(long, default_value = "tesseract")]
    pub tesseract: PathBuf,
    /// Extra Tesseract arguments, for example "--psm 6" (recorded with the result).
    #[arg(long, allow_hyphen_values = true)]
    pub tesseract_args: Option<String>,
    /// Use hOCR written by another engine instead: `<scan file name>.hocr` in this directory.
    #[arg(long)]
    pub hocr: Option<PathBuf>,
}

#[derive(Subcommand)]
pub enum SemanticCmd {
    /// Build or rebuild the passage index of the active release for an audience.
    Build {
        #[arg(long)]
        collection: Option<String>,
        #[arg(long)]
        trust: Option<PathBuf>,
        #[arg(long, default_value = "public")]
        audience: String,
        #[arg(long)]
        purpose: Option<String>,
    },
    /// Show the passage index and whether it matches the active release.
    Status {
        #[arg(long)]
        collection: Option<String>,
        #[arg(long)]
        trust: Option<PathBuf>,
        #[arg(long, default_value = "public")]
        audience: String,
    },
    /// Run evaluation cases (4eve.assistant-cases/1): decision accuracy, recall of relevant
    /// sources, citation validity and forbidden citations.
    Evaluate {
        cases: PathBuf,
        #[command(flatten)]
        scope: AssistScope,
    },
}

#[derive(Subcommand)]
pub enum AdminCmd {
    /// Issue a one-time code to sign in to the web curator workspace or confirm a critical
    /// action there (valid 10 minutes, works once).
    Code {
        #[arg(long = "as")]
        actor: String,
    },
    /// List curator workspace sessions that have not ended.
    Sessions,
    /// End curator workspace sessions: one, all of an identity, or all.
    End {
        #[arg(long, conflicts_with_all = ["identity", "all"])]
        session: Option<String>,
        #[arg(long, conflicts_with = "all")]
        identity: Option<String>,
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
pub enum SpecCmd {
    /// Write the stable error-code registry as JSON.
    ErrorCodes {
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Regenerate the public conformance test vectors (deterministic).
    Vectors {
        #[arg(long)]
        output: PathBuf,
    },
}

/// Stack for the thread that parses and runs a command. The main thread has 1 MB on Windows,
/// too little for the command tree in unoptimized builds; this keeps every platform alike.
const STACK_BYTES: usize = 16 * 1024 * 1024;

fn main() -> ExitCode {
    let worker = std::thread::Builder::new().name("4eve".into()).stack_size(STACK_BYTES).spawn(|| {
        let cli = Cli::parse();
        let out = common::Out { json: cli.json };
        match run(&cli, &out) {
            Ok(code) => code,
            Err(e) => common::fail(&out, &e),
        }
    });
    match worker.map(std::thread::JoinHandle::join) {
        Ok(Ok(code)) => ExitCode::from(code),
        Ok(Err(panic)) => std::panic::resume_unwind(panic),
        Err(e) => {
            eprintln!("4eve could not start: {e}");
            ExitCode::from(four_eve_core::error::exit::FAILURE)
        }
    }
}

fn run(cli: &Cli, out: &common::Out) -> four_eve_core::Result<u8> {
    let root = cli.root.as_deref();
    match &cli.command {
        Command::Init { offline: _, demo } => ws_cmds::init(root, *demo, out),
        Command::Identity(cmd) => ws_cmds::identity(root, cmd, out),
        Command::Collection(cmd) => ws_cmds::collection(root, cmd, out),
        Command::Import(args) => ws_cmds::import(root, args, out),
        Command::Convert(args) => ws_cmds::convert(args, out),
        Command::Harvest(args) => harvest_cmds::harvest(args, out),
        Command::Review(cmd) => ws_cmds::review(root, cmd, out),
        Command::Release(cmd) => ws_cmds::release(root, cmd, out),
        Command::Proposal(cmd) => proposal_cmds::proposal(root, cmd, out),
        Command::Sign { dir, actor, output } => proposal_cmds::sign(root, dir, actor, output.as_deref(), out),
        Command::Trust(cmd) => ws_cmds::trust(root, cmd, out),
        Command::Withdraw { edition, actor, reason_code } => ws_cmds::withdraw(root, edition, actor, reason_code, out),
        Command::Correct { edition, field, value, summary, actor } => ws_cmds::correct(root, edition, field, value, summary, actor, out),
        Command::Events { limit } => ws_cmds::events(root, *limit, out),
        Command::Export { collection, output, label } => ws_cmds::export(root, collection.as_deref(), output, label.as_deref(), out),
        Command::Catalog(cmd) => bundle_cmds::catalog(root, cmd, out),
        Command::Search(args) => bundle_cmds::search(root, args, out),
        Command::Read(args) => bundle_cmds::read(root, args, out),
        Command::Cite(args) => bundle_cmds::cite(root, args, out),
        Command::Verify { path, trust } => bundle_cmds::verify(path, trust, out),
        Command::Audit { path, trust, collection, full: _ } => bundle_cmds::audit(root, path.as_deref(), trust.as_deref(), collection.as_deref(), out),
        Command::Restore(args) => bundle_cmds::restore(args, out),
        Command::Repair(cmd) => stewardship_cmds::repair(root, cmd, out),
        Command::Custody(cmd) => stewardship_cmds::custody(root, cmd, out),
        Command::Case(cmd) => case_cmds::case(root, cmd, out),
        Command::Rights(cmd) => case_cmds::rights(root, cmd, out),
        Command::Serve(args) => bundle_cmds::serve(root, args, out),
        Command::Doctor => bundle_cmds::doctor(root, out),
        Command::Probe { url, ready } => node_cmds::probe(url, *ready, out),
        Command::Demo { workdir } => demo::run(workdir, out),
        Command::Spec(cmd) => match cmd {
            SpecCmd::ErrorCodes { output } => vectors::error_codes(output.as_deref(), out),
            SpecCmd::Vectors { output } => vectors::generate(output, out),
        },
        Command::Dist(cmd) => update_cmds::dist(cmd, out),
        Command::Update(cmd) => update_cmds::update(root, cmd, out),
        Command::Admin(cmd) => admin_api::command(root, cmd, out),
        Command::Package(cmd) => package_cmds::package(cmd, out),
        Command::Capacity(args) => capacity::run(&capacity::from_args(args)?, out),
        #[cfg(feature = "intelligence")]
        Command::Semantic(cmd) => intel_cmds::semantic(root, cmd, out),
        #[cfg(feature = "intelligence")]
        Command::Ask(args) => intel_cmds::ask(root, args, out),
        Command::Ocr(cmd) => text_cmds::ocr(root, cmd, out),
        #[cfg(feature = "intelligence")]
        Command::Graph(cmd) => graph_cmds::graph(root, cmd, out),
        #[cfg(not(feature = "intelligence"))]
        Command::Semantic(_) | Command::Ask(_) | Command::Graph(_) => Err(four_eve_core::Error::new(
            four_eve_core::Code::FeatureUnavailable,
            "this 4eve was built without the optional intelligence features (cargo feature `intelligence`); search, reading, verification and restore are unaffected",
        )),
        Command::Follow(cmd) => sync_cmds::follow(root, cmd, out),
        Command::Sync { collection, peer, dry_run, parallel, retries, max_bytes } => {
            sync_cmds::sync_command(root, collection.as_deref(), peer.as_deref(), *dry_run, *parallel, *retries, *max_bytes, out)
        }
        Command::Node(cmd) => node_cmds::node(root, cmd, out),
        Command::Peer(cmd) => node_cmds::peer(root, cmd, out),
        Command::Placement(cmd) => node_cmds::placement(root, cmd, out),
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    /// Clap checks a subcommand's definition only when it is parsed; check every one up front
    /// (for example `--version` arguments against the propagated version flag).
    #[test]
    fn every_command_definition_is_consistent() {
        super::Cli::command().debug_assert();
    }
}
