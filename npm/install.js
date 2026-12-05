#!/usr/bin/env node
// Downloads the matching prebuilt CACode binary from GitHub releases and
// verifies its SHA-256 before unpacking it into ./vendor.
"use strict";

const fs = require("fs");
const path = require("path");
const os = require("os");
const crypto = require("crypto");
const { execFileSync } = require("child_process");

const REPO = "cecepazhar/cacode";
const pkg = require("./package.json");

function target() {
  const key = `${process.platform}-${process.arch}`;
  const map = {
    "linux-x64": "x86_64-unknown-linux-gnu",
    "linux-arm64": "aarch64-unknown-linux-gnu",
    "darwin-x64": "x86_64-apple-darwin",
    "darwin-arm64": "aarch64-apple-darwin",
    "win32-x64": "x86_64-pc-windows-msvc",
  };
  const t = map[key];
  if (!t) throw new Error(`cacode: unsupported platform ${key}`);
  return t;
}

async function get(url, asBuffer) {
  const res = await fetch(url, {
    headers: { "User-Agent": `cacode-npm/${pkg.version}`, Accept: "application/vnd.github+json" },
    redirect: "follow",
  });
  if (!res.ok) throw new Error(`cacode: GET ${url} -> ${res.status}`);
  return asBuffer ? Buffer.from(await res.arrayBuffer()) : res.text();
}

async function main() {
  if (process.env.CACODE_SKIP_DOWNLOAD === "1") {
    console.log("cacode: CACODE_SKIP_DOWNLOAD=1, skipping binary download");
    return;
  }
  const t = target();
  const release = JSON.parse(await get(`https://api.github.com/repos/${REPO}/releases/latest`, false));
  const version = String(release.tag_name || "").replace(/^v/, "");
  if (!version) throw new Error("cacode: release has no tag_name");
  const assets = release.assets || [];
  const asset = assets.find((a) => a.name.includes(t) && /\.(tar\.gz|zip)$/.test(a.name));
  if (!asset) throw new Error(`cacode: no release asset for ${t}`);
  const base = asset.name.replace(/\.(tar\.gz|zip)$/, "");
  const sumAsset = assets.find((a) => a.name === `${base}.sha256`);
  if (!sumAsset) throw new Error(`cacode: release is missing ${base}.sha256`);

  const bytes = await get(asset.browser_download_url, true);
  const expected = (await get(sumAsset.browser_download_url, false)).trim().split(/\s+/)[0].toLowerCase();
  const actual = crypto.createHash("sha256").update(bytes).digest("hex");
  if (expected !== actual) throw new Error(`cacode: checksum mismatch (expected ${expected}, got ${actual})`);

  const vendor = path.join(__dirname, "vendor");
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "cacode-npm-"));
  const archive = path.join(tmp, asset.name);
  fs.writeFileSync(archive, bytes);
  fs.mkdirSync(vendor, { recursive: true });

  if (asset.name.endsWith(".zip")) {
    execFileSync("powershell", ["-NoProfile", "-Command", `Expand-Archive -Force -Path '${archive}' -DestinationPath '${tmp}'`], { stdio: "inherit" });
  } else {
    execFileSync("tar", ["xzf", archive, "-C", tmp], { stdio: "inherit" });
  }

  const found = [];
  (function walk(dir) {
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const p = path.join(dir, e.name);
      if (e.isDirectory()) walk(p);
      else if (e.name === "cacode" || e.name === "cacode.exe") found.push(p);
    }
  })(tmp);
  if (!found.length) throw new Error("cacode: archive contained no cacode binary");

  const dest = path.join(vendor, process.platform === "win32" ? "cacode.exe" : "cacode");
  fs.copyFileSync(found[0], dest);
  if (process.platform !== "win32") fs.chmodSync(dest, 0o755);
  fs.rmSync(tmp, { recursive: true, force: true });
  console.log(`cacode ${version} installed for ${t}`);
}

main().catch((e) => {
  console.error(String(e && e.message ? e.message : e));
  console.error(`cacode: download manually from https://github.com/${REPO}/releases`);
  process.exit(1);
});
