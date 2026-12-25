// CSS Custom Highlight API helpers: highlights never mutate the document, so text offsets
// used by anchors stay stable. When unsupported, highlights are simply not painted.

type HighlightWindow = Window & { CSS?: { highlights?: Map<string, unknown> }; Highlight?: new (...ranges: Range[]) => unknown };

export function setHighlight(win: Window | null | undefined, name: string, ranges: Range[]): boolean {
  const w = win as HighlightWindow | null | undefined;
  const registry = w?.CSS?.highlights;
  const Ctor = w?.Highlight;
  if (!registry || !Ctor) return false;
  if (ranges.length === 0) registry.delete(name);
  else registry.set(name, new Ctor(...ranges));
  return true;
}

export const HIGHLIGHT_NAMES = { note: "fv-note", find: "fv-find", current: "fv-find-current" } as const;

export function highlightCss(colors: { mark: string; markInk: string; find: string; findInk: string; current: string; currentInk: string }): string {
  return `::highlight(fv-note){background-color:${colors.mark};color:${colors.markInk}}::highlight(fv-find){background-color:${colors.find};color:${colors.findInk};text-decoration:underline}::highlight(fv-find-current){background-color:${colors.current};color:${colors.currentInk}}`;
}

/** Resolved theme colours, for documents (EPUB frames) that cannot read the page's CSS variables. */
export function themeColors() {
  const style = getComputedStyle(document.documentElement);
  const v = (name: string) => style.getPropertyValue(name).trim() || "#000";
  return {
    paper: v("--paper"),
    surface: v("--surface"),
    ink: v("--ink"),
    accent: v("--accent"),
    accentInk: v("--accent-ink"),
    mark: v("--mark"),
    markInk: v("--mark-ink"),
    amberSoft: v("--amber-soft"),
    focus: v("--focus"),
  };
}
