#!/usr/bin/env node
"use strict";

// Capture real Rune views and check geometry and control names independently
// of PNG rendering. Keep diagnostics local, including file tooltips in trees.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const {spawnSync} = require("node:child_process");
const target = path.resolve(__dirname, "../target");
const previous = path.join(target, "ui-gallery");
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
    collision: ["queue-problem", "pattern", "format", "destination"],
    history: ["history", "back"],
    help: ["help-scroll", "guide"],
    empty: ["window", "open"],
};
const sizes = [[970, 660, "light", 1], [1440, 900, "dark", 2]];
const scratch = fs.mkdtempSync(path.join(target, "gallery-"));
const binary = path.join(scratch, "capture");
const dir = path.join(scratch, "next");
fs.mkdirSync(dir, {recursive: true});

function run(args) {
    const p = spawnSync(binary, args, {
        encoding: "utf8", timeout: 60000,
        env: { ...process.env, HOME: scratch, TMPDIR: scratch, RUNE_PERF_WARN: "0" },
    });
    if (p.error) throw p.error;
    if (p.status !== 0) throw Error(p.stderr || "Rune capture failed");
    assert.doesNotMatch(p.stderr, /rune: (unkeyed sibling shift|duplicate key)|panicked at/i);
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
    const old = path.join(previous, base + ".png");
    const prior = "previous-" + base + ".png";
    const current = base + ".png";
    const status = !fs.existsSync(old) ? "new" : png.equals(fs.readFileSync(old)) ? "same" : "changed";
    const link = (file, title) => '<a href="' + file + '">' + title + '</a>';
    const img = (file, alt) => '<img loading="lazy" src="' + file + '" alt="' + alt + '">';
    const nameplate = name + " · " + width + " × " + height + " · " + theme;
    const caption = '<figcaption><strong>' + nameplate + '</strong> <span>' + status + '</span>' +
        '<small>' + link(current, "Current") + ' · ' + link(base + ".json", "Rune tree") + '</small></figcaption>';
    let compare = "";
    if (status === "changed") {
        fs.copyFileSync(old, path.join(dir, prior));
        compare = '<details><summary>Compare with previous</summary>' +
            '<p>' + link(prior, "Previous capture") + '</p>' + img(prior, "Previous " + base) +
            '<p>Difference · unchanged pixels are black</p><div class="diff">' +
            img(prior, "Previous " + base) + img(current, "Current " + base) + '</div></details>';
    }
    return { status, html: '<figure class="' + status + '">' + caption +
        link(current, img(current, base)) + compare + '</figure>' };
}

function gallery(figures) {
    const changed = figures.filter(x => x.status === "changed").length;
    const added = figures.filter(x => x.status === "new").length;
    const stats = figures.length + " views · " + changed + " changed · " + added + " new";
    const html = `<!doctype html><html lang="en"><meta charset="utf-8">
<title>Dubplate · Rune captures</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
body{background:#1b1d1e;color:#faf9f6;font:15px system-ui;margin:28px}
main{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(520px,100%),1fr));gap:26px;margin:26px auto}
img{display:block;width:100%;border-radius:8px}a,summary{color:#ff9168}
summary,label{cursor:pointer}figure{margin:0}figcaption,details{margin:12px 0}
summary{padding:6px 0}figcaption small{float:right}span{margin:0 6px;color:#a6aaa6}
.changed span,.new span{color:#ff9168}h1{font-size:23px}
.diff{display:grid;isolation:isolate}.diff img{grid-area:1/1}
.diff img+img{mix-blend-mode:difference}
#filter:checked~main figure.same{display:none}
</style>
<h1>Dubplate · Rune captures</h1><p>${stats}</p>
<input id="filter" type="checkbox"> <label for="filter">Hide unchanged views</label>
<main>${figures.map(x => x.html).join("\n")}</main></html>`;
    // A failed capture must leave the last successful comparison intact.
    fs.mkdirSync(previous, {recursive: true});
    fs.writeFileSync(path.join(dir, "index.html"), html);
    for (const file of fs.readdirSync(dir).filter(f => f !== "index.html").concat("index.html")) {
        fs.renameSync(path.join(dir, file), path.join(previous, file));
    }
    console.log(stats + " · target/ui-gallery/index.html");
}

try {
    // Cargo can replace the unqualified debug path while a different
    // feature set builds. All renders in this run use one private copy.
    fs.copyFileSync(path.join(target, "debug/dubplate-desktop"), binary, fs.constants.COPYFILE_FICLONE);
    const names = run(["--list-scenes"]).stdout.trim().split(/\s+/);
    assert.deepEqual([...names].sort(), Object.keys(fixtures).sort());
    const figures = [];
    for (const name of names) {
        for (const size of sizes) {
            try {
                figures.push(capture(name, ...size));
            } catch (e) {
                console.error(name, size[2], e.message);
                process.exitCode = 1;
            }
        }
    }
    if (!process.exitCode) gallery(figures);
    console.log(figures.length + "/" + names.length * sizes.length + " views passed");
} finally {
    fs.rmSync(scratch, {recursive:true, force:true});
}
