#!/usr/bin/env node
"use strict";

const path = require("path");
const fs = require("fs");
const { spawn } = require("child_process");

const bin = path.join(__dirname, "..", "vendor", process.platform === "win32" ? "cacode.exe" : "cacode");
if (!fs.existsSync(bin)) {
  console.error("cacode: binary missing. Reinstall with `npm rebuild @cecepazhar/cacode` or set CACODE_SKIP_DOWNLOAD=0.");
  process.exit(1);
}

const child = spawn(bin, process.argv.slice(2), { stdio: "inherit" });
child.on("error", (e) => {
  console.error(`cacode: ${e.message}`);
  process.exit(1);
});
child.on("exit", (code, signal) => {
  if (signal) process.kill(process.pid, signal);
  else process.exit(code === null ? 1 : code);
});
