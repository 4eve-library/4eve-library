// OCR word layers (application/vnd.4eve.ocr-layer+json, spec/v1/schemas/ocr-layer.schema.json):
// word positions and the engine's own confidence, shown over a page scan. A layer is checked like
// the importer checks it; one that fails is simply not shown (the scan and its texts still are).
import type { OcrLayer } from "@4eve/contracts";

export const OCR_LAYER_MEDIA_TYPE = "application/vnd.4eve.ocr-layer+json";
/** Words below this confidence (the engine's estimate, 0–100) are listed for checking. */
export const UNCERTAIN_BELOW = 60;
const MAX_WORDS = 2_000_000;

const isInt = (v: unknown, min = 0): v is number => Number.isInteger(v) && (v as number) >= min;
const isBox = (v: unknown, width: number, height: number): v is [number, number, number, number] => {
  if (!Array.isArray(v) || v.length !== 4 || !v.every((x) => isInt(x))) return false;
  const [x0, y0, x1, y1] = v as [number, number, number, number];
  return x0 <= x1 && x1 <= width && y0 <= y1 && y1 <= height;
};

/** The layer in `bytes`, or null when it is not a valid layer. */
export function parseOcrLayer(bytes: ArrayBuffer | Uint8Array): OcrLayer | null {
  let value: unknown;
  try {
    value = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
  } catch {
    return null;
  }
  if (!value || typeof value !== "object") return null;
  const layer = value as Partial<OcrLayer>;
  if (layer.schema !== "4eve.ocr-layer/1" || !Array.isArray(layer.pages) || layer.pages.length === 0) return null;
  if (!layer.engine || typeof layer.engine.name !== "string" || typeof layer.engine.version !== "string" || !Array.isArray(layer.languages)) return null;
  let words = 0;
  for (const [index, page] of layer.pages.entries()) {
    if (!page || page.number !== index + 1 || !isInt(page.width, 1) || !isInt(page.height, 1) || !Array.isArray(page.lines)) return null;
    for (const line of page.lines) {
      if (!line || !isBox(line.bbox, page.width, page.height) || !Array.isArray(line.words)) return null;
      for (const word of line.words) {
        words += 1;
        if (words > MAX_WORDS || !word || typeof word.text !== "string" || word.text === "" || /\p{Cc}/u.test(word.text)) return null;
        if (!isBox(word.bbox, page.width, page.height)) return null;
        if (word.confidence !== undefined && !(isInt(word.confidence) && word.confidence <= 100)) return null;
      }
    }
  }
  return layer as OcrLayer;
}

export interface UncertainWord {
  text: string;
  confidence: number;
  page: number;
}

/** Words the engine was unsure of, least confident first (then in reading order). */
export function uncertainWords(layer: OcrLayer, below = UNCERTAIN_BELOW): UncertainWord[] {
  const out: (UncertainWord & { order: number })[] = [];
  for (const page of layer.pages)
    for (const line of page.lines)
      for (const word of line.words) if (word.confidence !== undefined && word.confidence < below) out.push({ text: word.text, confidence: word.confidence, page: page.number, order: out.length });
  return out.sort((a, b) => a.confidence - b.confidence || a.order - b.order).map(({ text, confidence, page }) => ({ text, confidence, page }));
}

/** Mean word confidence (0–100), or null when the engine reported none. */
export function meanConfidence(layer: OcrLayer): number | null {
  let [sum, count] = [0, 0];
  for (const page of layer.pages)
    for (const line of page.lines)
      for (const word of line.words)
        if (word.confidence !== undefined) {
          sum += word.confidence;
          count += 1;
        }
  return count ? Math.round(sum / count) : null;
}
