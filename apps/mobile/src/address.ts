// Library addresses as people type them. `https://` is accepted for any host; plain `http://`
// only for a node on this device (loopback), as the CLI's sources and the web reader require.
// Parsed by hand: React Native's URL implementation does not provide every property.

const ADDRESS = /^(https?):\/\/(\[[0-9a-f:.]+\]|[a-z0-9.-]+)(?::(\d{1,5}))?(\/[^\s?#]*)?$/i;
// IPv6 loopback is left out: Android's network security configuration names hosts, not "::1".
const LOOPBACK = new Set(["127.0.0.1", "localhost"]);

/** The normalized base address (no trailing slash), or null when it is not acceptable. */
export function normalizeAddress(input: string): string | null {
  const match = ADDRESS.exec(input.trim());
  if (!match) return null;
  const [, scheme, rawHost, port, path] = match;
  const host = rawHost.toLowerCase();
  if (port !== undefined && (Number(port) < 1 || Number(port) > 65535)) return null;
  if (scheme.toLowerCase() === "http" && !LOOPBACK.has(host)) return null;
  const tail = (path ?? "").replace(/\/+$/, "");
  return `${scheme.toLowerCase()}://${host}${port !== undefined ? `:${port}` : ""}${tail}`;
}

/** Whether a normalized address points at a node on this device. */
export function isLoopback(address: string): boolean {
  const match = ADDRESS.exec(address);
  return !!match && LOOPBACK.has(match[2].toLowerCase());
}
