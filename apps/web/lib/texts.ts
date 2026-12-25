// The order an edition's texts are offered in and which ones a correction replaced, as the
// reference implementation decides them (crates/core/src/model.rs: superseded_texts and
// reading_order; crates/storage/src/transcribe.rs: derivation order).
import type { ArtifactView } from "./types";

const TEXT_ROLES = new Set(["ocr", "transcription"]);

export const isText = (a: ArtifactView) => a.media_type.startsWith("text/");
const cmp = (x: string, y: string) => (x < y ? -1 : x > y ? 1 : 0);
const performed = (a: ArtifactView) => a.transformation?.performed ?? "";

/** OCR texts and transcriptions from which another transcription derives: history, not current text. */
export function supersededTexts(artifacts: ArtifactView[]): Set<string> {
  const byId = new Map(artifacts.map((a) => [a.id, a]));
  const out = new Set<string>();
  for (const a of artifacts) {
    const parent = a.role === "transcription" && a.derived_from ? byId.get(a.derived_from) : undefined;
    if (parent && TEXT_ROLES.has(parent.role)) out.add(parent.id);
  }
  return out;
}

/** Texts first; current before replaced; originals, transcriptions, other texts, machine OCR; newer first. */
export function readingOrder(artifacts: ArtifactView[]): ArtifactView[] {
  const superseded = supersededTexts(artifacts);
  const rank = (a: ArtifactView) => (a.role === "original" ? 0 : a.role === "transcription" ? 1 : a.role === "ocr" ? 3 : 2);
  return [...artifacts].sort(
    (x, y) =>
      Number(!isText(x)) - Number(!isText(y)) ||
      Number(superseded.has(x.id)) - Number(superseded.has(y.id)) ||
      rank(x) - rank(y) ||
      cmp(performed(y), performed(x)) ||
      cmp(x.id, y.id),
  );
}

const DERIVATION_RANK: Record<string, number> = { original: 0, ocr: 1, "ocr-layer": 2, transcription: 3 };

export interface Derived {
  artifact: ArtifactView;
  /** 1 for files made directly from the root, 2 for files made from those, and so on. */
  depth: number;
}

/** Files made from `root`, directly or through other files; each right after the file it was made from. */
export function derivedFrom(artifacts: ArtifactView[], root: string): Derived[] {
  const rank = (a: ArtifactView) => DERIVATION_RANK[a.role] ?? 4;
  const sorted = [...artifacts].sort((x, y) => cmp(performed(x), performed(y)) || rank(x) - rank(y) || cmp(x.id, y.id));
  const out: Derived[] = [];
  const seen = new Set([root]);
  const visit = (parent: string, depth: number) => {
    for (const a of sorted) {
      if (a.derived_from !== parent || seen.has(a.id)) continue;
      seen.add(a.id);
      out.push({ artifact: a, depth });
      visit(a.id, depth + 1);
    }
  };
  visit(root, 1);
  return out;
}
