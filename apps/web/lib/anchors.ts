// Selection anchors for highlights, notes and bookmarks. An anchor records the artifact version
// (SHA-256), a position (chapter or page, block, offsets) and the quoted text with context, so it
// can be re-attached after an edition changes or reported as orphaned when the text is gone.

export interface Anchor {
  v: 1;
  sha256: string;
  chapter?: string;
  page?: number;
  block: number;
  start: number;
  end: number;
  quote: string;
  prefix: string;
  suffix: string;
}

export type Resolution =
  | { status: "exact" | "moved"; block: number; start: number; end: number }
  | { status: "orphaned" };

const CONTEXT = 32;

export function makeAnchor(blocks: readonly string[], block: number, start: number, end: number, sha256: string, where: { chapter?: string; page?: number } = {}): Anchor {
  const text = blocks[block] ?? "";
  const s = Math.max(0, Math.min(start, text.length));
  const e = Math.max(s, Math.min(end, text.length));
  return {
    v: 1,
    sha256,
    ...where,
    block,
    start: s,
    end: e,
    quote: text.slice(s, e),
    prefix: text.slice(Math.max(0, s - CONTEXT), s),
    suffix: text.slice(e, e + CONTEXT),
  };
}

function commonSuffix(a: string, b: string): number {
  let n = 0;
  while (n < a.length && n < b.length && a[a.length - 1 - n] === b[b.length - 1 - n]) n += 1;
  return n;
}

function commonPrefix(a: string, b: string): number {
  let n = 0;
  while (n < a.length && n < b.length && a[n] === b[n]) n += 1;
  return n;
}

/** Re-attach an anchor to `blocks` (the text of the same chapter or page in the current version). */
export function resolveAnchor(anchor: Anchor, blocks: readonly string[], sha256: string): Resolution {
  if (!anchor.quote) {
    // Bookmarks without a selection point at a block; keep them if the block still exists.
    if (anchor.block < blocks.length) return { status: anchor.sha256 === sha256 ? "exact" : "moved", block: anchor.block, start: 0, end: 0 };
    return { status: "orphaned" };
  }
  const here = blocks[anchor.block];
  if (anchor.sha256 === sha256 && here !== undefined && here.slice(anchor.start, anchor.end) === anchor.quote) {
    return { status: "exact", block: anchor.block, start: anchor.start, end: anchor.end };
  }
  let best: { block: number; start: number; score: number } | null = null;
  blocks.forEach((text, block) => {
    let from = text.indexOf(anchor.quote);
    while (from !== -1) {
      const before = text.slice(Math.max(0, from - CONTEXT), from);
      const after = text.slice(from + anchor.quote.length, from + anchor.quote.length + CONTEXT);
      const score = commonSuffix(before, anchor.prefix) + commonPrefix(after, anchor.suffix) - Math.min(Math.abs(block - anchor.block), 50) / 100;
      if (!best || score > best.score) best = { block, start: from, score };
      from = text.indexOf(anchor.quote, from + 1);
    }
  });
  if (!best) return { status: "orphaned" };
  const found = best as { block: number; start: number; score: number };
  const status = anchor.sha256 === sha256 && found.block === anchor.block && found.start === anchor.start ? "exact" : "moved";
  return { status, block: found.block, start: found.start, end: found.start + anchor.quote.length };
}
