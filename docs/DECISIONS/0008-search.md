# ADR-0008: Lexical search with SQLite FTS5 and an explicit folding normalizer

Status: accepted (2026-12-24)

**Decision.** Search uses a contentless FTS5 table over text folded in Rust (NFKD, combining
marks removed, Unicode case folding, a few letter mappings, punctuation to spaces). The same
folding is applied to queries, so `Targu Jiu` finds `Târgu Jiu`, comma-below and cedilla
letters match, and decomposed sequences match precomposed ones. Display text is stored
unmodified. Exact identifier matches (normalized ISBN-13, DOI) rank first; an exact title
match next; then BM25 with field weights; ties break by identifier. Typo suggestions come
from the audience's own vocabulary. Pagination cursors carry the snapshot digest.

**Alternatives.** FTS5 `remove_diacritics` only (does not cover compatibility forms or a
stable versioned rule); Tantivy (faster at large scale; reserved as an optional backend when
measurements justify it).

**Consequences.** The normalizer is versioned (`4eve-fold/1`); indexes built with another
version are refused and must be rebuilt.
