#!/usr/bin/env node
"use strict";

const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { spawnSync } = require("node:child_process");
const root = path.resolve(__dirname, "..");
const target = path.join(root, "target");

function run(cmd, args, options = {}) {
    const p = spawnSync(cmd, args, {
        encoding: "utf8", maxBuffer: 128 << 20,
        stdio: ["ignore", "pipe", "inherit"], cwd: root, ...options,
    });
    if (p.error) throw p.error;
    if (p.signal) throw Error(cmd + " received " + p.signal);
    if (p.status !== 0) throw Error(cmd + " exited " + p.status);
    return p.stdout;
}

function prepare() {
    // Use the CLI from the same commit as the linked host, even if a different
    // tear happens to be installed in PATH. No global installation is needed.
    const graph = JSON.parse(run("cargo", [
        "metadata", "--locked", "--format-version", "1",
        "--filter-platform", "aarch64-apple-darwin",
    ]));
    const host = graph.packages.find(pkg => pkg.name === "tear-host");
    const manifest = path.resolve(path.dirname(host.manifest_path), "../../Cargo.toml");
    const cliDir = path.join(target, "tear-cli");
    run("cargo", ["build", "--locked", "--release", "--manifest-path", manifest,
        "--target-dir", cliDir, "-p", "tear-cli", "--bin", "tear"]);
    const cli = path.join(cliDir, "release/tear");
    const lines = run("cargo", [
        "test", "--locked", "--release", "--no-run", "--message-format=json-render-diagnostics",
        "-p", "dubplate-desktop", "--bin", "dubplate-desktop",
    ]).trim().split("\n").map(line => JSON.parse(line));
    const binary = lines.find(m => m.reason === "compiler-artifact" && m.profile.test &&
        m.target.name === "dubplate-desktop" && m.executable);
    if (!binary) throw Error("missing desktop test binary");
    return { cli, exe: binary.executable };
}

function isolated(exe, fn) {
    const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "dubplate-test-"));
    try {
        const launcher = "#!/bin/sh\nexec \"$DUBPLATE_TEST_EXE\" --exact simulate::serve --ignored --nocapture --test-threads=1\n";
        fs.writeFileSync(path.join(scratch, "host"), launcher, {mode: 0o700});
        return fn({cwd: scratch, env: {
            HOME: scratch, TMPDIR: scratch, DUBPLATE_TEST_EXE: exe,
            PATH: process.env.PATH, DUBPLATE_FFMPEG: process.env.DUBPLATE_FFMPEG,
            LANG: "en_US.UTF-8",
        }});
    } finally {
        fs.rmSync(scratch, {recursive: true, force: true});
    }
}

const assert = require("node:assert/strict");
const {parseArgs} = require("node:util");
const models = ["batch", "scan", "conversion", "recovery", "drafts", "covers", "selection", "edits", "inline", "timeline", "browser"];
const {values, positionals} = parseArgs({ allowPositionals: true, options: {
    seeds: {type: "string", default: "41"},
    runs: {type: "string", default: "10"},
    "max-steps": {type: "string", default: "24"},
    replay: {type: "string"},
    regressions: {type: "boolean"},
    record: {type: "boolean"},
}});
const seeds = values.seeds.split("..").map(Number);
const first = seeds[0], last = seeds.at(-1), runs = Number(values.runs);
const steps = Number(values["max-steps"]);
assert(seeds.length <= 2 && seeds.every(n => Number.isSafeInteger(n) && n >= 0)
    && last >= first && Number.isSafeInteger(runs) && runs > 0 &&
    Number.isSafeInteger(steps) && steps > 0, "Invalid seeds, runs or max-steps");
assert(positionals.length <= 1 && (!positionals.length || models.includes(positionals[0])),
    "Choose one model or leave blank for all. Available models include " + models.join(", "));
assert(values.replay === undefined || (positionals.length === 1 && !values.regressions),
    "Replay needs a single model");
const selected = positionals.length ? positionals : models;
const savedCases = require("../desktop/src/simulate/regressions.json");
assert(savedCases.every(c => models.includes(c.model) && c.token && c.steps.length),
    "Each regression must name a supported model with a token and expected actions");
const cases = values.regressions
    ? savedCases.filter(c => selected.includes(c.model))
    : selected.map(model => ({model, token: values.replay}));
assert(cases.length, "No test cases");
const {cli, exe} = prepare();

function simulate({model, token, steps: saved}) {
    const replay = token !== undefined;
    if (replay) assert.match(token, /^tpbt1_[a-zA-Z0-9_-]+$/);
    const args = ["test", "--host", "./host", "--jobs", "1", "--json", "--masks", "stop", "--test", model];
    if (replay) args.push("--replay", token, "--twice");
    else args.push("--seeds", first + ".." + last, "--runs", String(runs), "--max-steps", String(steps));
    if (values.record) {
        const dir = fs.mkdtempSync(path.join(target, "replay-" + model + "-"));
        args.push("--record", dir);
        console.log("Recording to " + dir);
    }
    const p = isolated(exe, options => spawnSync(cli, args, {
        ...options, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"],
        maxBuffer: 128 << 20, timeout: 15 * 60 * 1000,
    }));
    if (p.error) throw p.error;
    if (p.signal) throw Error("Tear received " + p.signal);
    fs.writeFileSync(path.join(target, "simulate-" + model + ".json"), p.stdout);
    const r = JSON.parse(p.stdout);
    if (r.failure) {
        const failure = r.failure;
        console.error(model, failure.kind, failure.steps.map(s => s.step));
        console.error("just simulate-replay " + model + " " + failure.replayToken);
    }
    assert.equal(p.status, 0, model + " did not finish successfully");
    assert.equal(r.testId, model);
    assert.equal(r.status, "pass");
    assert.equal(r.verdict, "pass");
    assert.equal(r.masked, false);
    assert.equal(r.failure, null);
    if (replay) {
        assert.equal(r.operation, "replay");
        assert.equal(r.token, token);
        assert.equal(r.staleToken, false);
        assert.equal(r.replays, 2);
        assert.equal(r.identical, true);
        assert.equal(r.reproducedFailure, false);
        const actions = r.steps.map(step => step.step);
        assert(actions.length && actions.length === r.totalSteps);
        if (saved) assert.deepEqual(actions, saved, model + " replay changed actions");
        console.log(model + " · replayed twice · " + JSON.stringify(actions));
    } else {
        const count = (last - first + 1) * runs;
        assert.equal(r.operation, "test");
        assert.equal(r.timeBudgetReached, false);
        assert.equal(r.runs, count);
        assert.equal(r.passed, count);
        assert.equal(r.failedRuns, 0);
        assert.equal(r.totalSteps, count * steps);
        if (r.seeds || last > first) {
            assert.equal(r.seeds.length, last - first + 1);
            for (const [i, batch] of r.seeds.entries()) {
                assert.equal(batch.seed, first + i);
                assert.equal(batch.runs, runs);
                assert.equal(batch.passed, runs);
                assert.equal(batch.totalSteps, runs * steps);
            }
        }
        console.log(model + " · " + count + " trials · " + r.totalSteps + " steps · seeds " + values.seeds);
    }
}

for (const item of cases) simulate(item);
