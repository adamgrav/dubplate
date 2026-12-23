"use strict";

// Assemble the Windows app, its update archive and its installer on the
// release Mac. The programs come from scripts/windows/build.ps1.
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync: exec } = require("node:child_process");
const { join } = path;
process.chdir(join(__dirname, "../.."));
const [programs, media, codecs] = process.argv.slice(2).map(dir => path.resolve(dir));
if (!codecs) throw Error("Run just windows <folder with the built programs>");

const version = fs.readFileSync("desktop/Cargo.toml", "utf8").match(/^version = "([0-9.]+)"$/m)[1];
const output = path.resolve("target/windows", version);
const stage = fs.mkdtempSync(path.resolve("target/windows-"));
const app = join(stage, "Dubplate");

function program(source, dest) {
  const bytes = fs.readFileSync(source);
  const pe = bytes.readUInt32LE(0x3c);
  if (bytes.toString("latin1", 0, 2) !== "MZ" || bytes.readUInt16LE(pe + 4) !== 0x8664) {
    throw Error("Expected a 64-bit Windows program at " + source);
  }
  for (const text of ["VCRUNTIME140", "libgcc_s", "libwinpthread", "\\Users\\", "/Users/"]) {
    if (["latin1", "utf16le"].some(form => bytes.includes(Buffer.from(text, form)))) {
      throw Error(source + " contains " + text);
    }
  }
  fs.writeFileSync(dest, bytes);
}

try {
  for (const dir of ["Helpers", "samples", "Notices"]) {
    fs.mkdirSync(join(app, dir), { recursive: true });
  }
  program(join(programs, "dubplate-desktop.exe"), join(app, "Dubplate.exe"));
  program(join(programs, "dubplate-setup.exe"), join(stage, "setup.exe"));
  for (const f of ["ffmpeg.exe", "ffprobe.exe"]) {
    program(join(media, "bin", f), join(app, "Helpers", f));
  }
  // Generate the demo album afresh rather than trust the working copy.
  const demos = join(stage, "generated");
  exec("bash", ["fixtures/generate.sh", demos, "--demo"], { stdio: "inherit" });
  for (const f of ["01.flac", "02.flac", "03.m4a"]) {
    fs.copyFileSync(join(demos, f), join(app, "samples", f));
  }
  const config = fs.readFileSync(join(media, "share/dubplate/config.mak"), "utf8");
  require("../notices.cjs")(join(app, "Notices"), media, codecs,
    ["libmp3lame", "libogg", "libopus", "libvorbis", "libz"], {
      target: "x86_64-pc-windows-msvc",
      packages: ["dubplate-desktop", "dubplate-setup"],
      ffmpeg: ["FFmpeg for 64-bit Windows", ...config.split("\n")
        .filter(line => /^(FFMPEG_CONFIGURATION|CC_IDENT)=/.test(line))].join("\n") + "\n",
    });

  const name = `Dubplate-${version}-Windows-x64`;
  const files = join(stage, "download");
  fs.mkdirSync(files);
  exec("/usr/bin/zip", ["-q", "-X", "-9", "-r", join(files, name + ".zip"), "Dubplate"], { cwd: stage });
  exec("cargo", ["run", "--locked", "-q", "-p", "dubplate-setup", "--features", "pack",
    "--bin", "dubplate-pack", "--", join(stage, "setup.exe"), join(files, name + ".zip"),
    join(files, name + "-Setup.exe")], { stdio: "inherit" });
  fs.mkdirSync(path.dirname(output), { recursive: true });
  fs.rmSync(output, { recursive: true, force: true });
  fs.renameSync(files, output);
  fs.rmSync(stage, { recursive: true });
  for (const f of fs.readdirSync(output)) {
    console.log(join(output, f), (fs.statSync(join(output, f)).size / 1e6).toFixed(1) + " MB");
  }
} catch (e) {
  console.error("Packaging failed. Staging directory retained at " + stage);
  throw e;
}
