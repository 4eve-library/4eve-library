import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";

// WCAG 2.2 contrast for every theme, computed from the tokens in globals.css.
const css = readFileSync(path.join(__dirname, "..", "app", "globals.css"), "utf8");

function block(selector: string): Record<string, string> {
  const start = css.indexOf(selector);
  if (start < 0) throw new Error(`no ${selector} block`);
  const open = css.indexOf("{", start);
  const close = css.indexOf("}", open);
  const tokens: Record<string, string> = {};
  for (const m of css.slice(open + 1, close).matchAll(/--([\w-]+):\s*(#[0-9a-f]{6}|var\(--[\w-]+\))/gi)) tokens[m[1]!] = m[2]!;
  for (const [k, v] of Object.entries(tokens)) if (v.startsWith("var(")) tokens[k] = tokens[v.slice(6, -1)] ?? v;
  return tokens;
}

function luminance(hex: string): number {
  const channel = (i: number) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

const THEMES = {
  light: block('[data-theme="light"]'),
  dark: block('[data-theme="dark"]'),
  "dark (system)": block(":root:not([data-theme])"),
  sepia: block('[data-theme="sepia"]'),
  contrast: block('[data-theme="contrast"]'),
};

// [foreground, background, minimum]: 4.5 for text (WCAG 1.4.3), 3 for UI boundaries and focus (1.4.11).
const PAIRS: [string, string, number][] = [
  ["ink", "paper", 4.5],
  ["ink", "surface", 4.5],
  ["ink", "sunken", 4.5],
  ["muted", "paper", 4.5],
  ["muted", "surface", 4.5],
  ["muted", "sunken", 4.5],
  ["accent", "paper", 4.5],
  ["accent", "surface", 4.5],
  ["accent-strong", "surface", 4.5],
  ["accent-ink", "accent", 4.5],
  ["accent-ink", "accent-strong", 4.5],
  ["ink", "accent-soft", 4.5],
  ["accent", "accent-soft", 4.5],
  ["amber-ink", "paper", 4.5],
  ["amber-ink", "amber-soft", 4.5],
  ["error", "paper", 4.5],
  ["error", "surface", 4.5],
  ["error", "error-soft", 4.5],
  ["ok", "paper", 4.5],
  ["ok", "ok-soft", 4.5],
  ["warn", "paper", 4.5],
  ["warn", "warn-soft", 4.5],
  ["mark-ink", "mark", 4.5],
  ["line-strong", "paper", 3],
  ["line-strong", "surface", 3],
  ["focus", "paper", 3],
  ["focus", "surface", 3],
  ["focus", "sunken", 3],
];

describe("theme contrast", () => {
  for (const [theme, tokens] of Object.entries(THEMES)) {
    it(`${theme} meets WCAG 2.2 AA for every semantic pair`, () => {
      const failures: string[] = [];
      for (const [fg, bg, min] of PAIRS) {
        const a = tokens[fg];
        const b = tokens[bg];
        expect(a, `${theme} lacks --${fg}`).toBeDefined();
        expect(b, `${theme} lacks --${bg}`).toBeDefined();
        const ratio = contrast(a!, b!);
        if (ratio < min) failures.push(`${fg} on ${bg}: ${ratio.toFixed(2)} < ${min}`);
      }
      expect(failures).toEqual([]);
    });
  }

  it("system dark tokens equal the explicit dark theme", () => {
    expect(THEMES["dark (system)"]).toEqual(THEMES.dark);
  });
});
