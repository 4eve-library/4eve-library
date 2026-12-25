// Interface strings from the shared catalog (packages/i18n): English is canonical and the
// default; Romanian is complete. Plural categories follow CLDR for whole numbers.

export type Language = "en" | "ro";
export type Messages = Record<string, string | Record<string, string>>;
export type Translate = (key: string, vars?: Record<string, string | number>) => string;

/** CLDR plural category of a whole number. */
export function pluralCategory(language: Language, n: number): "one" | "few" | "other" {
  if (n === 1) return "one";
  if (language === "ro" && (n === 0 || (n % 100 >= 1 && n % 100 <= 19))) return "few";
  return "other";
}

export function translator(messages: Messages, language: Language): Translate {
  return (key, vars = {}) => {
    let value = messages[key] ?? key;
    if (typeof value === "object") {
      const count = Number(vars.count ?? 0);
      value = value[pluralCategory(language, count)] ?? value.other ?? key;
    }
    return String(value).replace(/\{(\w+)\}/g, (match, name: string) => (name in vars ? String(vars[name]) : match));
  };
}

/** Sizes in decimal units, as the rest of 4Eve reports them. */
export function formatSize(bytes: number, language: Language): string {
  const [unit, size] = bytes >= 1e9 ? ["GB", 1e9] : bytes >= 1e6 ? ["MB", 1e6] : ["kB", 1e3];
  const value = Math.round((bytes / size) * 10) / 10;
  return `${language === "ro" ? String(value).replace(".", ",") : String(value)} ${unit}`;
}
