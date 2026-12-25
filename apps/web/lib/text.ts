export interface TextBlock {
  kind: "title" | "heading" | "paragraph";
  text: string;
}

const TERMINAL = /[.,;:!?…"'”’»)\]]$/u;

/**
 * Split a plain-text file into blocks separated by blank lines. The first block is the title;
 * short single-line blocks without closing punctuation are treated as headings for navigation.
 */
export function splitText(raw: string): TextBlock[] {
  const text = raw.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");
  const parts = text
    .split(/\n[ \t]*\n+/)
    .map((p) => p.replace(/^\n+|\s+$/g, ""))
    .filter((p) => p.trim() !== "");
  return parts.map((part, index) => {
    if (index === 0 && parts.length > 1 && !part.includes("\n") && part.length <= 120) return { kind: "title", text: part };
    if (!part.includes("\n") && part.length <= 60 && !TERMINAL.test(part) && parts.length > 2) return { kind: "heading", text: part };
    return { kind: "paragraph", text: part };
  });
}

/**
 * Case- and accent-insensitive form of `text` with a map from each folded code unit to its
 * offset in the original, so matches found in the folded text can be mapped back exactly.
 * Combining marks are dropped, which also matches decomposed text such as "a\u0302".
 */
export function foldWithMap(text: string): { folded: string; map: number[] } {
  let folded = "";
  const map: number[] = [];
  let index = 0;
  for (const ch of text) {
    const base = ch.normalize("NFD").replace(/\p{M}+/gu, "").toLowerCase();
    for (let i = 0; i < base.length; i += 1) map.push(index);
    folded += base;
    index += ch.length;
  }
  map.push(index);
  return { folded, map };
}

export interface FindHit {
  block: number;
  start: number;
  end: number;
}

/** Find all occurrences of `query` in `blocks`, ignoring case and diacritics. */
export function findInBlocks(blocks: readonly string[], query: string, limit = 500): FindHit[] {
  const needle = foldWithMap(query.trim()).folded;
  if (!needle) return [];
  const hits: FindHit[] = [];
  blocks.forEach((text, block) => {
    const { folded, map } = foldWithMap(text);
    let at = folded.indexOf(needle);
    while (at !== -1 && hits.length < limit) {
      let end = map[at + needle.length] ?? text.length;
      // Include combining marks that follow the last matched character.
      while (end < text.length && /\p{M}/u.test(text[end] ?? "")) end += 1;
      hits.push({ block, start: map[at] ?? 0, end });
      at = folded.indexOf(needle, at + needle.length);
    }
  });
  return hits;
}

/** Character offset of (node, offset) within `container`'s text. */
export function offsetWithin(container: Node, node: Node, offset: number): number {
  const range = container.ownerDocument!.createRange();
  range.selectNodeContents(container);
  range.setEnd(node, offset);
  return range.toString().length;
}

/** DOM range covering [start, end) of `container`'s text, or null when out of bounds. */
export function rangeFor(container: Node, start: number, end: number): Range | null {
  const doc = container.ownerDocument!;
  const walker = doc.createTreeWalker(container, 4 /* NodeFilter.SHOW_TEXT */);
  const range = doc.createRange();
  let seen = 0;
  let startSet = false;
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const length = (node as Text).data.length;
    if (!startSet && start <= seen + length) {
      range.setStart(node, start - seen);
      startSet = true;
    }
    if (startSet && end <= seen + length) {
      range.setEnd(node, end - seen);
      return range;
    }
    seen += length;
  }
  return null;
}
