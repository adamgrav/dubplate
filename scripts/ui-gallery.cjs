#!/usr/bin/env node
"use strict";

// Capture real Rune views and check geometry and control names independently
// of PNG rendering. Keep diagnostics local, including file tooltips in trees.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const {spawnSync} = require("node:child_process");
const target = path.resolve(__dirname, "../target");
const binary = path.join(target, "debug/dubplate-desktop");
const dir = path.join(target, "ui-gallery");
const fixtures = {
    album: ["track-0", "viewport", "tag-TITLE", "graph", "waveform"],
    compare: ["graph-a", "graph", "listen-A", "listen-B"],
    table: ["column-scroll", "tag-ALBUMARTIST", "columns"],
    artwork: ["image-well", "choose-art", "front", "back", "leaflet"],
    rename: ["batch-panel", "rename", "stage-batch", "batch-input"],
    review: ["review-scroll", "copy-folder", "write"],
    drafts: ["draft-scroll", "open-draft-0", "discard-draft-0"],
    retry: ["draft-warning", "draft-stay", "draft-retry", "draft-abandon"],
    convert: ["format", "quality", "pattern", "job-0", "destination"],
    history: ["history", "back"],
    help: ["help-scroll", "guide"],
    empty: ["window", "open"],
};
const sizes = [[970, 660, "light", 1], [1440, 900, "dark", 2]];
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "dubplate-gallery-"));
fs.mkdirSync(dir, {recursive: true});

function run(args) {
    const p = spawnSync(binary, args, {
        encoding: "utf8", timeout: 60000,
        env: { ...process.env, HOME: scratch, TMPDIR: scratch, RUNE_PERF_WARN: "0" },
    });
    if (p.error) throw p.error;
    if (p.status !== 0) throw Error(p.stderr || "Rune capture failed");
    return p;
}

function capture(name, width, height, theme, scale) {
    const base = name + "-" + theme + "-" + width;
    const image = path.join(dir, base + ".png");
    const tree = path.join(dir, base + ".json");
    const p = run(["--scene", name, "--size", width + "x" + height, "--theme", theme,
        "--scale", String(scale), "--settle", "--chrome", "--tree", tree, "--snap", image]);
    assert.match(p.stderr + p.stdout, /, 0 overlapping elements/, "Window control overlap");
    const png = fs.readFileSync(image);
    assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [width * scale, height * scale]);
    const data = JSON.parse(fs.readFileSync(tree, "utf8"));
    assert.deepEqual(data.viewport, [width, height]);
    assert.equal(data.dark_system, theme === "dark");
    const nodes = new Map(data.elements.filter(e => e.key).map(e => [e.key, e]));
    const header = nodes.has("toolbar") ? "toolbar" : "page-header";
    const first = header === "toolbar" ? "logo" : "back";
    for (const key of [header, first, ...fixtures[name]]) {
        const e = nodes.get(key);
        assert(e, "Missing " + key);
        const [x, y, w, h] = e.rect;
        assert(x >= -1 && y >= -1 && w > 0 && h > 0 && x + w <= width + 1 && y + h <= height + 1,
            key + " out of bounds " + e.rect);
    }
    if (name === "table") {
        // The row viewport spans the full scrollable width. The picker
        // belongs to the outer frame and must remain visible.
        const [left, , w] = nodes.get("column-scroll").rect;
        const [button, , bw] = nodes.get("columns").rect;
        assert(button >= left && button + bw <= left + w);
        assert(nodes.get("viewport").rect[2] >= w);
    }
    const [x, y, , h] = nodes.get(first).rect;
    assert(x >= 95 && Math.abs(y + h / 2 - nodes.get(header).rect[3] / 2) <= 1,
        "Misaligned title bar");
    for (const e of data.elements) {
        if (e.focusable || e.role === "button" || e.role === "textbox") {
            assert(e.label?.trim(), "Missing accessible label for " + e.path);
        }
    }
    return '<figure><a href="' + base + '.png"><img loading="lazy" src="' + base + '.png" alt="' +
        base + '"></a><figcaption>' + name + " · " + width + " × " + height + " · " + theme +
        ' · <a href="' + base + '.json">Rune tree</a></figcaption></figure>';
}

try {
    const names = run(["--list-scenes"]).stdout.trim().split(/\s+/);
    assert.deepEqual([...names].sort(), Object.keys(fixtures).sort());
    let passed = 0;
    const figures = [];
    for (const name of names) {
        for (const size of sizes) {
            try {
                figures.push(capture(name, ...size));
                passed++;
            } catch (e) {
                console.error(name, size[2], e.message);
                process.exitCode = 1;
            }
        }
    }
    const html = '<!doctype html><meta charset="utf-8"><title>Dubplate · Rune captures</title>' +
        '<style>body{background:#202225;color:#faf9f6;font:15px system-ui;margin:28px}main{display:grid;' +
        'grid-template-columns:repeat(auto-fit,minmax(min(520px,100%),1fr));gap:26px}' +
        'img{width:100%;border-radius:8px}a{color:#ff9168}figure{margin:0}figcaption{margin-top:8px}</style>' +
        '<h1>Dubplate · Rune captures</h1><main>' + figures.join("\n") + '</main>';
    fs.writeFileSync(path.join(dir, "index.html"), html);
    console.log(passed + "/" + names.length * sizes.length + " views passed · target/ui-gallery/index.html");
} finally {
    fs.rmSync(scratch, {recursive:true, force:true});
}
