#!/usr/bin/env node
// Starts Colchis. The first run fetches the program for this computer from the GitHub release
// and compares it with the checksum that came with this package.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";

const { version, sums } = JSON.parse(readFileSync(new URL("./package.json", import.meta.url)));
const os = { linux: "linux", darwin: "macos", win32: "windows" }[process.platform];
const arch = os === "windows" ? "x86_64" : { x64: "x86_64", arm64: "arm64" }[process.arch];
const file = `colchis-${os}-${arch}.tar.gz`;

function fail(why) {
  console.error(`colchis: ${why}`);
  process.exit(1);
}

/** The one file we need out of a tar archive. */
function untar(tar, name) {
  for (let at = 0; at + 512 <= tar.length; ) {
    const text = (from, to) => tar.toString("utf8", at + from, at + to).split("\0")[0];
    const size = parseInt(text(124, 136), 8) || 0;
    if (text(0, 100) === name) return tar.subarray(at + 512, at + 512 + size);
    at += 512 + Math.ceil(size / 512) * 512;
  }
}

async function program() {
  if (!sums[file]) fail(`there is no build for ${process.platform} on ${process.arch}. With Rust: cargo install --git https://github.com/draconitic-labs/colchis --locked`);
  const cache = process.env.XDG_CACHE_HOME || (os === "windows" && process.env.LOCALAPPDATA) || join(homedir(), ".cache");
  const dir = join(cache, "colchis", "bin", version);
  const name = os === "windows" ? "colchis.exe" : "colchis";
  const path = join(dir, name);
  if (existsSync(path)) return path;
  const url = `https://github.com/draconitic-labs/colchis/releases/download/v${version}/${file}`;
  const got = await fetch(url).catch((e) => fail(`could not download ${url}: ${e.cause?.message ?? e.message}`));
  if (!got.ok) fail(`could not download ${url}: HTTP ${got.status}`);
  const bytes = Buffer.from(await got.arrayBuffer());
  if (createHash("sha256").update(bytes).digest("hex") !== sums[file]) fail(`the checksum of ${file} does not match`);
  mkdirSync(dir, { recursive: true });
  const part = `${path}.${process.pid}`;
  writeFileSync(part, untar(gunzipSync(bytes), name));
  chmodSync(part, 0o755);
  renameSync(part, path);
  return path;
}

const child = spawn(await program(), process.argv.slice(2), { stdio: "inherit" });
for (const s of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(s, () => child.kill(s));
child.on("error", (e) => fail(e.message));
child.on("exit", (code, signal) => (signal ? process.kill(process.pid, signal) : process.exit(code)));
