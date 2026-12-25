// Workaround for Next.js 16 static export: the router requests segment prefetch files as
// `__next.<segment path with "/" replaced by ".">.txt` (convertSegmentPathToStaticExportFilename),
// but the exporter writes nested segments as `__next.<first>/<rest>.txt`. Without this step every
// prefetch of a nested route returns 404 on any static host. Remove when Next writes flat names.
import { copyFileSync, existsSync, readdirSync, statSync } from "node:fs";
import path from "node:path";

/** Copy nested segment files to the flat names the client requests; returns the number copied. */
export function flattenSegmentFiles(out) {
  let copied = 0;
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const full = path.join(dir, name);
      if (!statSync(full).isDirectory()) continue;
      if (name.startsWith("__next.")) {
        const nested = [];
        const collect = (d, prefix) => {
          for (const n of readdirSync(d)) {
            const f = path.join(d, n);
            if (statSync(f).isDirectory()) collect(f, `${prefix}.${n}`);
            else if (n.endsWith(".txt")) nested.push([f, `${prefix}.${n}`]);
          }
        };
        collect(full, name);
        for (const [file, flat] of nested) {
          const target = path.join(dir, flat);
          if (!existsSync(target)) {
            copyFileSync(file, target);
            copied += 1;
          }
        }
      } else walk(full);
    }
  };
  walk(out);
  return copied;
}
