import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
export const WEB_OUT = path.join(REPO, "apps", "web", "out");

export function binary(): string {
  const exe = process.platform === "win32" ? "4eve.exe" : "4eve";
  for (const candidate of [process.env.FOUR_EVE_BIN, path.join(REPO, "target", "debug", exe), path.join(REPO, "target", "release", exe)]) {
    if (candidate && existsSync(candidate)) return candidate;
  }
  throw new Error("The 4eve CLI is not built. Run: cargo build -p four_eve_cli");
}

export interface RunningNode {
  url: string;
  child: ChildProcess;
  stop: () => Promise<void>;
}

/** Start `4eve serve` on a random loopback port and wait until it reports its address. */
export function startNode(root: string, env: Record<string, string> = {}, args: string[] = []): Promise<RunningNode> {
  if (!existsSync(path.join(WEB_OUT, "index.html"))) throw new Error("apps/web/out is missing. Run: pnpm --filter @4eve/web build");
  const child = spawn(binary(), ["--json", "serve", "--root", root, "--listen", "127.0.0.1:0", "--web", WEB_OUT, ...args], { env: { ...process.env, ...env }, stdio: ["ignore", "pipe", "pipe"] });
  return new Promise((resolve, reject) => {
    let out = "";
    let err = "";
    const timer = setTimeout(() => reject(new Error(`node did not start: ${out} ${err}`)), 120_000);
    child.stderr!.on("data", (d) => (err += String(d)));
    child.stdout!.on("data", (d) => {
      out += String(d);
      const m = out.match(/"listening":\s*"([^"]+)"/);
      if (m) {
        clearTimeout(timer);
        resolve({
          url: m[1]!,
          child,
          stop: () =>
            new Promise<void>((done) => {
              if (child.exitCode !== null || child.signalCode !== null) return done();
              child.once("exit", () => done());
              child.kill();
            }),
        });
      }
    });
    child.once("exit", (code) => {
      clearTimeout(timer);
      reject(new Error(`node exited with ${code}: ${out} ${err}`));
    });
  });
}

export default async function globalSetup() {
  const work = mkdtempSync(path.join(os.tmpdir(), "4eve-e2e-"));
  execFileSync(binary(), ["--json", "demo", "--workdir", path.join(work, "demo")], { stdio: "pipe" });
  const node = await startNode(path.join(work, "demo", "library"), {}, ["--share", "--assistant", "--graph"]);
  process.env.E2E_BASE_URL = node.url;
  process.env.E2E_LIBRARY = path.join(work, "demo", "library");
  return async () => {
    await node.stop();
    rmSync(work, { recursive: true, force: true });
  };
}
