// Collect the notices for the locked desktop dependency graph. This is an
// inventory for review. Shipping the app still requires a release decision.
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync: exec } = require("node:child_process");
const target = "aarch64-apple-darwin";
const read = file => fs.readFileSync(file, "utf8");
// A first build may still need manifests for development dependencies.
const cargo = (...args) => exec("cargo", [...args, "--locked"],
  { encoding: "utf8", maxBuffer: 16 * 1024 * 1024 });

// These published crates omit upstream notices. Map their .cargo_vcs_info
// revisions to the exact files from the corresponding repository roots.
const upstream = new Map([
  ["d7d2fa23ceaa5e6096c923b081040e5d81b3b9df", "objc2-LICENSE.md"],
  ["bdd04c1ee9e89ed1972a8eb9bf6320746748f896", "lofty-rs-LICENSE-MIT"],
  ["221b81038c528bf3fc364a8ab5cc4b2e52f7dbfc", "dasp-LICENSE-MIT"],
  ["7b1abfd750a2cacaea71d6a56ecfb83cb7de560b", "objc2-LICENSE.md"],
  ["8d214f5477365ffcbcbb7de058c86ed9a518efb7", "objc2-LICENSE.md"],
  ["2e7481b7d6fcea998e69be8e8d27ed9fab4910a9", "lofty-rs-LICENSE-MIT"],
  ["0c9c8222fb78d870b3b7068645197cc16c63560d", "lofty-rs-LICENSE-MIT"],
  ["97c3bb9b2363c0b46ac1633858bf1054fd02a980", "dasp-LICENSE-MIT"],
]);

function rustNotices(dir) {
  const meta = JSON.parse(cargo("metadata", "--format-version", "1", "--filter-platform", target));
  const graph = cargo("tree", "--package", "dubplate-desktop", "--edges", "normal",
    "--prefix", "none", "--no-dedupe", "--target", target);
  const versions = new Set(graph.trim().split("\n").map(line => line.split(" ", 2).join(" ")));
  const rune = meta.packages.find(p => p.name === "rune");
  const runeRoot = path.resolve(path.dirname(rune.manifest_path), "../..");
  const seen = new Map();
  const packages = [];
  for (const p of meta.packages) {
    const id = p.name + " v" + p.version;
    if (!versions.delete(id) || !p.source) continue;
    if (!p.license) throw Error("Review license for " + id);
    const root = path.dirname(p.manifest_path);
    const files = fs.readdirSync(root)
      .filter(f => /^(?:licen[cs]e|unlicense|copying|copyright|notice)(?:$|[-_.])/i.test(f))
      .map(f => path.join(root, f))
      .filter(f => fs.statSync(f).isFile());
    if (p.source === rune.source) files.push(path.join(runeRoot, "LICENSE"));
    if (!files.length) {
      const commit = JSON.parse(read(path.join(root, ".cargo_vcs_info.json"))).git.sha1;
      const fallback = upstream.get(commit);
      if (!fallback) throw Error("Review upstream notice for " + id);
      files.push(path.join(__dirname, "notices", fallback));
    }
    const refs = [];
    for (const file of files.sort()) {
      const body = read(file);
      if (!body.trim()) throw Error("Empty notice for " + id);
      if (!seen.has(body)) seen.set(body, seen.size + 1);
      refs.push("[" + seen.get(body) + "]");
    }
    packages.push(id + " · " + p.license + " · " + refs.join(" ") + "\n" + (p.repository || p.source));
  }
  // The loudness meter is adapted from a crate that is now only a test dependency.
  packages.push("Adapted in the engine: ebur128 0.1.11 · MIT · [" + (seen.size + 1) + "]\nhttps://github.com/sdroege/ebur128");
  seen.set(read(path.join(__dirname, "notices", "ebur128-LICENSE")), seen.size + 1);
  if (versions.size) throw Error("Missing package information: " + [...versions].join(", "));
  const text = ["Rust dependency inventory", "Target " + target, "Rune " + rune.source,
    ...packages, ...[...seen].map(([body, i]) => "[" + i + "]\n" + body)];
  fs.writeFileSync(path.join(dir, "Rust.txt"), text.join("\n\n") + "\n");
  for (const font of ["Inter", "IBMPlexMono"]) {
    const name = font + "-LICENSE.txt";
    fs.copyFileSync(path.join(runeRoot, "crates/rune-text-fonts/assets", name), path.join(dir, name));
  }
  console.log(packages.length + " Rust dependencies, " + seen.size + " distinct notices and two font licenses");
}

// Match the actual relocated libraries, including transitive dependencies,
// to the upstream notices extracted by media-notices.nix.
const providers = new Map([
  ["libmp3lame", "lame"], ["libmpg123", "mpg123"], ["libogg", "libogg"],
  ["libopus", "libopus"], ["libvorbis", "libvorbis"], ["libvorbisenc", "libvorbis"],
  ["libz", "zlib"],
]);

module.exports = function notices(dir, media, codecs, libraries) {
  fs.copyFileSync("LICENSE", path.join(dir, "Dubplate-LICENSE.txt"));
  rustNotices(dir);
  for (const f of ["COPYING.LGPLv2.1", "LICENSE.md"]) {
    fs.copyFileSync(path.join(media, "share/dubplate", f), path.join(dir, "FFmpeg-" + f));
  }
  const files = fs.readdirSync(codecs);
  for (const name of libraries) {
    const pkg = providers.get(name.split(".")[0]);
    if (!pkg || !files.some(f => f.startsWith(pkg + "-"))) {
      throw Error("Review bundled library and notices for " + name);
    }
  }
  for (const f of files) fs.copyFileSync(path.join(codecs, f), path.join(dir, f));
  const version = exec(path.join(media, "bin/ffmpeg"), ["-version"], {encoding:"utf8"});
  if (/--enable-(?:gpl|nonfree|version3)\b/.test(version)) {
    throw Error("Review FFmpeg license and build configuration");
  }
  fs.writeFileSync(path.join(dir, "FFmpeg-build.txt"), version);
  for (const file of fs.readdirSync(dir)) {
    if (!read(path.join(dir, file)).trim()) throw Error("Empty notice: " + file);
  }
};
