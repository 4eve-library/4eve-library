import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex } from "@noble/hashes/utils.js";

/** Lowercase hex SHA-256, computed in JavaScript (no platform crypto needed, also over plain HTTP on this device). */
export function sha256Hex(data: Uint8Array): string {
  return bytesToHex(sha256(data));
}
