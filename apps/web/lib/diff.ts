// Word-by-word comparison of two texts of one edition, page by page (pages are separated by form
// feeds), as `4eve ocr compare` does (crates/core/src/textdiff.rs). Used to show what a checked
// transcription changed in the machine OCR it was made from.

/** Pages larger than this (words × words) are reported as changed as a whole. */
export const MAX_PAGE_CELLS = 4_000_000;

export type SegmentKind = "same" | "removed" | "added";

/** A run of words with the same status; `text` keeps the line breaks of its own text. */
export interface Segment {
  kind: SegmentKind;
  text: string;
  /** What separates it from the preceding word of its own text: "" at the start of a page, else "\n" or " ". */
  before: string;
}

export interface PageDiff {
  page: number;
  segments: Segment[];
  /** Too large to compare word by word: one removal and one addition. */
  wholePage: boolean;
  changes: number;
  wordsA: number;
  wordsB: number;
  unchanged: number;
}

export interface TextDiff {
  pages: PageDiff[];
  wordsA: number;
  wordsB: number;
  unchanged: number;
  changes: number;
  changedPages: number;
}

interface Word {
  text: string;
  start: number;
  end: number;
}

function pages(text: string): Word[][] {
  const out: Word[][] = [[]];
  for (const m of text.matchAll(/\f|[^\s]+/g)) {
    if (m[0] === "\f") out.push([]);
    else out[out.length - 1]!.push({ text: m[0], start: m.index ?? 0, end: (m.index ?? 0) + m[0].length });
  }
  return out;
}

const slice = (text: string, words: Word[], from: number, to: number) => (to > from ? text.slice(words[from]!.start, words[to - 1]!.end) : "");
const gap = (text: string, words: Word[], from: number) => {
  if (from === 0 || from >= words.length) return "";
  return text.slice(words[from - 1]!.end, words[from]!.start).includes("\n") ? "\n" : " ";
};

function comparePage(page: number, a: string, wa: Word[], b: string, wb: Word[]): PageDiff {
  const result: PageDiff = { page, segments: [], wholePage: false, changes: 0, wordsA: wa.length, wordsB: wb.length, unchanged: 0 };
  const push = (kind: SegmentKind, text: string, before: string) => {
    if (!text) return;
    const last = result.segments[result.segments.length - 1];
    if (last && last.kind === kind) last.text += `${before || " "}${text}`;
    else result.segments.push({ kind, text, before });
  };
  const [n, m] = [wa.length, wb.length];
  if (n * m > MAX_PAGE_CELLS) {
    result.wholePage = true;
    if (n === m && wa.every((w, i) => w.text === wb[i]!.text)) {
      result.unchanged = n;
      push("same", slice(b, wb, 0, m), "");
    } else {
      result.changes = 1;
      push("removed", slice(a, wa, 0, n), "");
      push("added", slice(b, wb, 0, m), "");
    }
    return result;
  }
  // Longest common subsequence of words, by dynamic programming from the end.
  const width = m + 1;
  const table = new Uint32Array((n + 1) * width);
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      table[i * width + j] = wa[i]!.text === wb[j]!.text ? table[(i + 1) * width + j + 1]! + 1 : Math.max(table[(i + 1) * width + j]!, table[i * width + j + 1]!);
    }
  }
  let [i, j] = [0, 0];
  let pending: [number, number] | null = null;
  let sameFrom = -1;
  const flushSame = (to: number) => {
    if (sameFrom >= 0) push("same", slice(b, wb, sameFrom, to), gap(b, wb, sameFrom));
    sameFrom = -1;
  };
  const flushChange = () => {
    if (!pending) return;
    result.changes += 1;
    push("removed", slice(a, wa, pending[0], i), gap(a, wa, pending[0]));
    push("added", slice(b, wb, pending[1], j), gap(b, wb, pending[1]));
    pending = null;
  };
  while (i < n || j < m) {
    if (i < n && j < m && wa[i]!.text === wb[j]!.text) {
      flushChange();
      if (sameFrom < 0) sameFrom = j;
      result.unchanged += 1;
      i += 1;
      j += 1;
      continue;
    }
    flushSame(j);
    pending ??= [i, j];
    if (j < m && (i === n || table[i * width + j + 1]! >= table[(i + 1) * width + j]!)) j += 1;
    else i += 1;
  }
  flushChange();
  flushSame(j);
  return result;
}

/** Compare `a` (for example machine OCR) with `b` (for example its checked transcription). */
export function diffTexts(a: string, b: string): TextDiff {
  const [pa, pb] = [pages(a), pages(b)];
  const out: TextDiff = { pages: [], wordsA: 0, wordsB: 0, unchanged: 0, changes: 0, changedPages: 0 };
  for (let p = 0; p < Math.max(pa.length, pb.length); p++) {
    const page = comparePage(p + 1, a, pa[p] ?? [], b, pb[p] ?? []);
    out.pages.push(page);
    out.wordsA += page.wordsA;
    out.wordsB += page.wordsB;
    out.unchanged += page.unchanged;
    out.changes += page.changes;
    if (page.changes) out.changedPages += 1;
  }
  return out;
}
