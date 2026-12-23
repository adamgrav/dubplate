// Assemble a local, ad hoc signed Apple Silicon app. Only the staged copy
// is modified. An older build stays in place until the new one passes.
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync: exec } = require("node:child_process");
const { join, basename } = path;
process.chdir(join(__dirname, ".."));
const output = path.resolve("target/Dubplate.app");
const [media, codecs] = process.argv.slice(2);
if (![media, codecs].every(dir => dir && path.isAbsolute(dir))) throw Error("Run just bundle");
const stage = fs.mkdtempSync(path.resolve("target/bundle-"));
const app = join(stage, "Dubplate.app");
const contents = join(app, "Contents");
const frameworks = join(contents, "Frameworks");
const resources = join(contents, "Resources");
const binary = join(contents, "MacOS/Dubplate");
const linked = new Map();
const tool = (name, ...args) =>
  exec("/usr/bin/" + name, args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
const deps = (file) => tool("otool", "-L", file).trimEnd().split("\n")
  .slice(1).map(s => s.trim().split(" (compatibility version")[0]);
const sign = (p) => tool("codesign", "--force", "--sign", "-", "--timestamp=none", p);

function relocate(src, dest, lib = false) {
  fs.copyFileSync(src, dest);
  fs.chmodSync(dest, 0o755);
  const changes = [];
  if (lib) changes.push("-id", "@rpath/" + basename(dest));
  for (const dep of deps(dest)) {
    if (!dep.startsWith("/nix/store/")) continue;
    const name = basename(dep);
    if (lib && name === basename(dest)) continue;
    if (name === "libiconv.2.dylib") {
      changes.push("-change", dep, "/usr/lib/libiconv.2.dylib");
      continue;
    }
    const local = join(frameworks, name);
    if (!linked.has(name)) {
      linked.set(name, fs.realpathSync(dep));
      relocate(dep, local, true);
    } else if (linked.get(name) !== fs.realpathSync(dep)) {
      throw Error("Conflicting libraries for " + name);
    }
    changes.push("-change", dep, (lib ? "@loader_path/" : "@loader_path/../Frameworks/") + name);
  }
  for (const [, rpath] of tool("otool", "-l", dest)
    .matchAll(/cmd LC_RPATH\s+cmdsize \d+\s+path (.+) \(offset /g)) {
    if (rpath.startsWith("/nix/")) changes.push("-delete_rpath", rpath);
  }
  if (changes.length) tool("install_name_tool", ...changes, dest);
  for (const dep of deps(dest)) {
    if (!/^(\/System\/Library\/|\/usr\/lib\/|@loader_path\/)/.test(dep)
        && !(lib && dep === "@rpath/" + basename(dest))) {
      throw Error("Unexpected dependency " + dep);
    }
  }
  if (tool("lipo", "-archs", dest).trim() !== "arm64") throw Error("Unexpected architecture " + dest);
  const min = tool("otool", "-l", dest).match(/\bminos ([0-9.]+)/);
  if (!min || parseFloat(min[1]) > 14) throw Error("Unsupported deployment target for " + dest);
  sign(dest);
}

function verify() {
  tool("plutil", "-lint", join(contents, "Info.plist"));
  sign(app);
  tool("codesign", "--verify", "--deep", "--strict", app);
  const home = join(stage, "Empty Home");
  fs.mkdirSync(home);
  const env = { HOME: home, TMPDIR: home + "/", PATH: "/usr/bin:/bin", LANG: "en_US.UTF-8" };
  const helper = join(contents, "Helpers/ffmpeg");
  const protocols = exec(helper, ["-v", "quiet", "-protocols"], { env, encoding: "utf8" })
    .split("\n").filter(s => s.startsWith(" ")).map(s => s.trim()).sort().join(",");
  if (protocols !== "file,file,pipe,pipe") throw Error("Unexpected media protocols " + protocols);
  exec(binary, ["--self-check"], { cwd: home, env, stdio: "inherit" });
}

try {
  for (const dir of ["Frameworks", "MacOS", "Helpers", "Resources/samples", "Resources/Notices"]) {
    fs.mkdirSync(join(contents, dir), { recursive: true });
  }
  const version = fs.readFileSync("desktop/Cargo.toml", "utf8").match(/^version = "([0-9.]+)"$/m)[1];
  fs.writeFileSync(join(contents, "Info.plist"),
    fs.readFileSync("scripts/Info.plist", "utf8").replace("@VERSION@", version));
  fs.copyFileSync("desktop/assets/icons/App.icns", join(resources, "App.icns"));
  // Never pick up local edits, personal artwork or an unrelated file that
  // happens to share a name with one of the developer fixtures.
  const demos = join(stage, "generated");
  exec("bash", ["fixtures/generate.sh", demos, "--demo"], { stdio: "inherit" });
  const tracks = ["01.flac", "02.flac", "03.m4a"];
  const size = tracks.reduce((n, f) => n + fs.statSync(join(demos, f)).size, 0);
  if (size > 2 * 1024 * 1024) throw Error("Demo album exceeds 2 MiB");
  for (const f of tracks) {
    fs.copyFileSync(join(demos, f), join(resources, "samples", f));
  }
  relocate("target/packaged/dubplate-desktop", binary);
  const bytes = fs.readFileSync(binary);
  if ([process.cwd(), process.env.HOME].some(dir => dir && dir !== "/" && bytes.includes(dir + "/"))) {
    throw Error("The app binary contains local source paths");
  }
  for (const f of ["ffmpeg", "ffprobe"]) {
    relocate(join(media, "bin", f), join(contents, "Helpers", f));
  }
  require("./notices.cjs")(join(resources, "Notices"), media, codecs, linked.keys(), {
    target: "aarch64-apple-darwin",
    packages: ["dubplate-desktop"],
    ffmpeg: exec(join(media, "bin/ffmpeg"), ["-version"], { encoding: "utf8" }),
  });
  console.log("Bundled libraries", [...linked.keys()].join(", "));
  verify();
  const old = join(stage, "previous.app");
  if (fs.existsSync(output)) {
    const id = tool("plutil", "-extract", "CFBundleIdentifier", "raw", join(output, "Contents/Info.plist")).trim();
    if (!["io.github.adamgrav.Dubplate", "local.dubplate.app", "local.dubplate.preview"].includes(id)
        || fs.lstatSync(output).isSymbolicLink()) throw Error("Unexpected item at " + output);
    fs.renameSync(output, old);
  }
  try {
    fs.renameSync(app, output);
  } catch (e) {
    if (fs.existsSync(old)) fs.renameSync(old, output);
    throw e;
  }
  console.log("Verified " + output);
  fs.rmSync(stage, { recursive: true });
} catch (e) {
  console.error("Bundle failed. Staging directory retained at " + stage);
  throw e;
}
