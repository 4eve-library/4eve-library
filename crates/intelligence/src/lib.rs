//! Optional intelligence for 4Eve Library (milestone M6).
//!
//! Everything here is optional: verification, restore, search and reading never depend on it,
//! and the CLI builds without it (`--no-default-features`). It works only on what the
//! audience may both index and read, checks permissions again before anything is shown, and
//! never generates text: answers are verbatim quotations with exact citations, or an
//! abstention.
//!
//! * [`embed`]: the provider-neutral [`embed::Embedder`] interface and a local, dependency-free
//!   lexical hashing model, versioned by model id, dimensions and preprocessing.
//! * [`passages`]: segmentation of permitted texts into citable passages.
//! * [`semantic`]: a disposable passage index bound to one release and audience, rebuilt when
//!   either changes; hybrid retrieval fuses BM25 and vector ranks.
//! * [`assist`]: the extractive research assistant, citation validation and the evaluator.
//! * [`ocr`]: OCR providers (a local Tesseract binary, or any engine's hOCR) producing OCR
//!   layers with page coordinates and per-word confidence.
//! * [`graph`]: a knowledge graph of a release for an audience, with declared, quoted and
//!   inferred edges, each with provenance and confidence; inferred ones can be reviewed.

pub mod assist;
pub mod embed;
pub mod graph;
pub mod ocr;
pub mod passages;
pub mod semantic;
