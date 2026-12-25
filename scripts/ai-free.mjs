#!/usr/bin/env node
// Mandatory release test: a 4eve built without every optional AI dependency works.
//
//   node scripts/ai-free.mjs
//
// 1. The CLI's dependency tree without default features contains no intelligence crate.
// 2. That build is free of warnings (clippy with warnings as errors), so code needed only by the
//    optional features cannot rot unnoticed.
// 3. The whole CLI test suite passes in that build (the assistant, recognition and graph
//    commands report FEATURE_UNAVAILABLE; tests/ai_free.rs checks that).
import { spawnSync } from "node:child_process";

const cargo = process.env.CARGO ?? "cargo";
const AI_CRATES = ["four_eve_intelligence"];

const tree = spawnSync(cargo, ["tree", "-p", "four_eve_cli", "--no-default-features", "-e", "normal", "--prefix", "none"], { encoding: "utf8" });
if (tree.status !== 0) {
  console.error(tree.stderr);
  process.exit(1);
}
const present = AI_CRATES.filter((name) => tree.stdout.split("\n").some((line) => line.startsWith(`${name} `)));
if (present.length) {
  console.error(`AI-free build still depends on: ${present.join(", ")}`);
  process.exit(1);
}
console.log(`dependency tree without default features: no ${AI_CRATES.join(", ")}`);

const lint = spawnSync(cargo, ["clippy", "--workspace", "--no-default-features", "--all-targets", "--", "-D", "warnings"], { stdio: "inherit" });
if (lint.status !== 0) process.exit(lint.status ?? 1);
console.log("clippy without default features: clean");

const test = spawnSync(cargo, ["test", "-p", "four_eve_cli", "--no-default-features"], { stdio: "inherit" });
process.exit(test.status ?? 1);
