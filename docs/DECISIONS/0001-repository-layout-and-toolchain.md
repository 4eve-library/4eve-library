# ADR-0001: Repository layout and pinned toolchain

Status: accepted (2026-12-24)

**Context.** The repository was empty except for the master prompt. The brief prefers a
pnpm + Turborepo workspace and a Cargo workspace.

**Decision.** Cargo workspace with crates `core` (portable, no network, no database),
`policy`, `storage`, `catalog`, `cli` (binary `4eve`, also hosts the local node). pnpm
workspace for `apps/web`, `packages/i18n`, `packages/contracts`. Pinned toolchains:
Rust 1.100.1 (`rust-toolchain.toml`), Node 26.12.1, pnpm 12.3.4, Python ≥ 3.8 for the
independent verifier (tested with 3.14.11). Crate and package versions are pinned in
`Cargo.lock` and `pnpm-lock.yaml`.

TypeScript is pinned to **6.0.3**, not the latest 7.1.2: `eslint-config-next@16.5.3` and
`typescript-eslint@8.77.0` declare `typescript >=4.8.4 <6.1.0`.

**Alternatives.** A separate `crates/node` crate (deferred until the HTTP surface stabilizes;
the server is a module of the CLI binary today); a single language for everything (rejected:
the independent verifier must be a different implementation).

**Consequences.** Two ecosystems to keep current; `docs/STATUS.md` lists exact commands.
