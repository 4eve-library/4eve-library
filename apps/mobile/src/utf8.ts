// UTF-8 for the reader and the shelf, independent of the JavaScript engine's TextEncoder and
// TextDecoder support. Invalid sequences decode to U+FFFD, as the WHATWG decoder does.

export function encodeUtf8(text: string): Uint8Array {
  const out: number[] = [];
  for (const ch of text) {
    const cp = ch.codePointAt(0) ?? 0xfffd;
    if (cp < 0x80) out.push(cp);
    else if (cp < 0x800) out.push(0xc0 | (cp >> 6), 0x80 | (cp & 0x3f));
    else if (cp < 0x10000) out.push(0xe0 | (cp >> 12), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
    else out.push(0xf0 | (cp >> 18), 0x80 | ((cp >> 12) & 0x3f), 0x80 | ((cp >> 6) & 0x3f), 0x80 | (cp & 0x3f));
  }
  return Uint8Array.from(out);
}

export function decodeUtf8(bytes: Uint8Array): string {
  const parts: string[] = [];
  let chunk: number[] = [];
  const push = (cp: number) => {
    chunk.push(cp);
    if (chunk.length >= 8192) {
      parts.push(String.fromCodePoint(...chunk));
      chunk = [];
    }
  };
  let i = bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf ? 3 : 0;
  while (i < bytes.length) {
    const b = bytes[i];
    const need = b < 0x80 ? 0 : b >= 0xc2 && b <= 0xdf ? 1 : b >= 0xe0 && b <= 0xef ? 2 : b >= 0xf0 && b <= 0xf4 ? 3 : -1;
    if (need === 0) {
      push(b);
      i += 1;
      continue;
    }
    if (need < 0) {
      push(0xfffd);
      i += 1;
      continue;
    }
    let cp = b & (0xff >> (need + 2));
    let j = 1;
    for (; j <= need; j += 1) {
      const c = bytes[i + j];
      // The second byte's range rules out overlong forms, surrogates and values past U+10FFFF.
      const low = j === 1 && b === 0xe0 ? 0xa0 : j === 1 && b === 0xf0 ? 0x90 : 0x80;
      const high = j === 1 && b === 0xed ? 0x9f : j === 1 && b === 0xf4 ? 0x8f : 0xbf;
      if (c === undefined || c < low || c > high) break;
      cp = (cp << 6) | (c & 0x3f);
    }
    if (j <= need) {
      push(0xfffd);
      i += j;
      continue;
    }
    push(cp);
    i += need + 1;
  }
  if (chunk.length) parts.push(String.fromCodePoint(...chunk));
  return parts.join("");
}
