/** Lowercase hex SHA-256 of the given bytes (WebCrypto; requires a secure context). */
export async function sha256Hex(data: ArrayBuffer | Uint8Array): Promise<string> {
  if (!globalThis.crypto?.subtle) {
    // Plain-HTTP LAN origins have no WebCrypto: refuse rather than show unverified bytes.
    throw Object.assign(new Error("INSECURE_CONTEXT"), { code: "INSECURE_CONTEXT" });
  }
  const view = data instanceof Uint8Array ? data : new Uint8Array(data);
  const digest = await crypto.subtle.digest("SHA-256", view as Uint8Array<ArrayBuffer>);
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
}

/** Bytes are shown only when they match the checksum published in the signed release. */
export async function verifyBytes(data: ArrayBuffer, expected: string): Promise<boolean> {
  return (await sha256Hex(data)) === expected.toLowerCase();
}
