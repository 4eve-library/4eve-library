// Allow-list sanitizer for EPUB XHTML. Output is rendered in a sandboxed iframe without
// script permission and under the page CSP; this sanitizer is the first of those layers.

const KEEP = new Set(
  (
    "a abbr address article aside b bdi bdo blockquote br caption cite code col colgroup dd del details dfn div dl dt em " +
    "figcaption figure footer h1 h2 h3 h4 h5 h6 header hgroup hr i img ins kbd li main mark nav ol p pre q rp rt ruby s samp " +
    "section small span strong sub summary sup table tbody td tfoot th thead time tr u ul var wbr " +
    "math mi mn mo ms mtext mrow msup msub msubsup mfrac msqrt mroot mtable mtr mtd munder mover munderover mspace semantics annotation"
  ).split(" "),
);

// Dropped with their content.
const DROP = new Set(
  "script style iframe frame frameset object embed applet form input button select textarea option link meta base noscript template canvas audio video source track svg portal dialog".split(" "),
);

const GLOBAL_ATTRS = new Set(["id", "class", "lang", "dir", "title", "role", "aria-label", "aria-labelledby", "aria-describedby", "aria-hidden"]);
const ELEMENT_ATTRS: Record<string, Set<string>> = {
  a: new Set(["href"]),
  img: new Set(["src", "alt", "width", "height"]),
  td: new Set(["colspan", "rowspan", "headers"]),
  th: new Set(["colspan", "rowspan", "scope", "headers"]),
  ol: new Set(["start", "reversed", "type"]),
  li: new Set(["value"]),
  time: new Set(["datetime"]),
  col: new Set(["span"]),
  colgroup: new Set(["span"]),
  details: new Set(["open"]),
  math: new Set(["display"]),
};

const EPUB_NS = "http://www.idpf.org/2007/ops";

export interface SanitizeContext {
  /** Zip path of the document being sanitized (for resolving relative references). */
  path: string;
  /** Resolve a zip path to an object URL for an image, or null when absent. */
  imageUrl: (zipPath: string) => string | null;
  /** True when the zip path is a document of this book (an internal link target). */
  isDocument: (zipPath: string) => boolean;
}

export function resolvePath(base: string, ref: string): string | null {
  if (/^[a-z][a-z0-9+.-]*:/i.test(ref) || ref.startsWith("/") || ref.startsWith("\\")) return null;
  const parts = base.split("/");
  parts.pop();
  for (const segment of decodeURIComponentSafe(ref).split("/")) {
    if (segment === "" || segment === ".") continue;
    if (segment === "..") {
      if (parts.length === 0) return null;
      parts.pop();
    } else parts.push(segment);
  }
  return parts.join("/");
}

function decodeURIComponentSafe(value: string): string {
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}

function safeStyle(style: string): string | null {
  return /url\s*\(|expression\s*\(|javascript:|@import|behavio(u)?r\s*:|-moz-binding/i.test(style) ? null : style;
}

/** Remove remote references and active constructs from book CSS. */
export function sanitizeCss(css: string): string {
  return css
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/@import[^;]*;?/gi, "")
    .replace(/@font-face\s*\{[^}]*\}/gi, "")
    .replace(/url\s*\([^)]*\)/gi, "none")
    .replace(/expression\s*\([^)]*\)/gi, "none")
    .replace(/(behavio(u)?r|-moz-binding)\s*:[^;}]*/gi, "")
    .replace(/position\s*:\s*fixed/gi, "position: static");
}

/**
 * Return a sanitized HTML copy of `source` (an XHTML element, usually <body>), owned by `target`.
 * Unknown elements are unwrapped, dangerous ones dropped, attributes allow-listed and links rewritten.
 */
export function sanitizeInto(source: Element, target: Document, ctx: SanitizeContext): HTMLElement {
  const out = target.createElement("div");
  const copy = (node: Node, parent: Node) => {
    if (node.nodeType === 3) {
      parent.appendChild(target.createTextNode((node as Text).data));
      return;
    }
    if (node.nodeType !== 1) return;
    const el = node as Element;
    const name = el.localName.toLowerCase();
    if (DROP.has(name)) return;
    if (!KEEP.has(name)) {
      for (const child of Array.from(el.childNodes)) copy(child, parent);
      return;
    }
    const clean = target.createElement(name);
    for (const attr of Array.from(el.attributes)) {
      const attrName = attr.localName.toLowerCase();
      if (attr.namespaceURI === EPUB_NS && attrName === "type") {
        clean.setAttribute("data-epub-type", attr.value);
        continue;
      }
      if (attr.name === "xml:lang") {
        clean.setAttribute("lang", attr.value);
        continue;
      }
      if (attr.name === "style") {
        const style = safeStyle(attr.value);
        if (style) clean.setAttribute("style", style);
        continue;
      }
      if (!(GLOBAL_ATTRS.has(attrName) || ELEMENT_ATTRS[name]?.has(attrName))) continue;
      if (name === "a" && attrName === "href") {
        const value = attr.value.trim();
        if (value.startsWith("#")) clean.setAttribute("data-internal", `${ctx.path}${value}`);
        else if (/^(https?:|mailto:)/i.test(value)) clean.setAttribute("data-external", value);
        else {
          const [file = "", fragment] = value.split("#");
          const resolved = resolvePath(ctx.path, file);
          if (resolved && ctx.isDocument(resolved)) clean.setAttribute("data-internal", fragment ? `${resolved}#${fragment}` : resolved);
        }
        clean.setAttribute("href", "#");
        continue;
      }
      if (name === "img" && attrName === "src") {
        const resolved = resolvePath(ctx.path, attr.value.trim());
        const url = resolved ? ctx.imageUrl(resolved) : null;
        if (url) clean.setAttribute("src", url);
        continue;
      }
      clean.setAttribute(attrName, attr.value);
    }
    if (name === "img" && !clean.hasAttribute("src")) {
      // Remote or missing image: keep its description as text, drop the element.
      const alt = el.getAttribute("alt")?.trim();
      if (alt) {
        const note = target.createElement("span");
        note.setAttribute("data-missing-image", "");
        note.textContent = `[${alt}]`;
        parent.appendChild(note);
      }
      return;
    }
    if (name === "img" && !clean.hasAttribute("alt")) clean.setAttribute("alt", "");
    parent.appendChild(clean);
    for (const child of Array.from(el.childNodes)) copy(child, clean);
  };
  for (const child of Array.from(source.childNodes)) copy(child, out);
  return out;
}
