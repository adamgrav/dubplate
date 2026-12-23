"use strict";

// Run the actual supervisor on disposable copies. The parent test process
// must exit before the supervisor can exchange bundles and launch the app.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const { setTimeout: delay } = require("node:timers/promises");

const root = path.resolve(__dirname, "..");
const target = path.join(root, "target");
const read = file => fs.readFileSync(file, "utf8");
const run = (tool, args, env = process.env) => execFileSync(tool, args, {
    cwd: root, env, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"],
});

async function check() {
    const previous = process.argv[2];
    assert.match(previous, /^\d+\.\d+\.\d+$/);
    const version = read(path.join(root, "desktop/Cargo.toml")).match(/^version = "([0-9.]+)"$/m)[1];
    const build = run("cargo", ["test", "--locked", "-p", "dubplate-desktop",
        "--no-run", "--message-format=json-render-diagnostics"]);
    const host = build.trim().split("\n").map(line => JSON.parse(line))
        .find(m => m.profile?.test && m.target.name === "dubplate-desktop" && m.executable);
    assert(host);
    const args = ["--ignored", "--exact", "update::backend::tests::signed_upgrade", "--nocapture"];
    const home = fs.mkdtempSync(path.join(target, "test-update-"));
    const updates = path.join(home, "Library/Application Support/Dubplate/Updates");
    const env = { HOME: home, TMPDIR: home + "/", PATH: "/usr/bin:/bin",
        LANG: "en_US.UTF-8", DUBPLATE_PREVIOUS: previous };
    try {
        assert.match(run(host.executable, args, env), /1 passed/);
        const output = run(host.executable, args, { ...env, DUBPLATE_TEST_RELAUNCH: "yes" });
        const folder = output.match(/^Test install in (.+)$/m)?.[1];
        assert.equal(path.dirname(folder), home);
        const app = path.join(folder, "Dubplate.app");
        const exe = path.join(app, "Contents/MacOS/Dubplate");
        const log = path.join(updates, "apply.log");
        const receipt = path.join(updates, "installed-bundle.json");
        for (let n = 0; n < 180; n++) {
            if (fs.existsSync(path.join(updates, "apply-error.json"))) break;
            const launch = fs.existsSync(log) && read(log).match(/ launched .* \(pid (\d+)\)/);
            if (launch && fs.existsSync(receipt)) {
                const pid = Number(launch[1]);
                assert(pid > 1);
                // Only close the new process at this exact temporary path.
                assert.equal(run("/bin/ps", ["-p", String(pid), "-o", "command="]).trim(), exe);
                process.kill(pid, "SIGTERM");
                assert.equal(JSON.parse(read(receipt)).version, version);
                run("/usr/bin/codesign", ["--verify", "--deep", "--strict", app]);
                console.log("Verified rollback and restart from " + previous + " to " + version);
                return;
            }
            await delay(250);
        }
        throw Error(fs.existsSync(log) ? read(log) : "Update supervisor did not start");
    } finally {
        fs.rmSync(home, { recursive: true, force: true });
    }
}
check().catch(error => { console.error(error.message); process.exitCode = 1; });
