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
    album: ["file-tree","folders-only","sidebar-cover","track-0", "viewport", "tag-TITLE", "graph", "waveform"],
    spectrum: ["graph", "graph-legend", "scale", "fft", "png", "tag-TITLE"],
    reveal: ["graph", "graph-legend", "track-0"],
    classic: ["graph", "graph-legend", "scale", "fft", "png"],
    inline: ["inline", "track-0", "viewport", "tag-ARTIST"],
    collection: ["file-tree", "parent-folder", "favorite", "favorites-0", "recent-0", "graph-a", "graph", "paired-metrics"],
    compare: ["graph-a", "graph", "listen-A", "listen-B", "difference", "paired-metrics"],
    bandwidth: ["graph-a", "graph", "graph-a-readout", "graph-readout", "back-album", "difference", "last-results"],
    difference: ["graph-difference", "difference", "difference-summary", "difference-metrics", "listen-A", "listen-B"],
    table: ["column-scroll", "tag-ALBUMARTIST", "columns"],
    fields: ["extra-name","field-list","field-options","suggest-ORIGINALDATE","extra-value","extra-add","field-hint"],
    artwork: ["image-well", "choose-art", "front", "back", "leaflet"],
    "art-split": ["art-split", "art-zoom", "art-close", "art-quality", "apply-resize"],
    "art-preview": ["art-preview", "art-result", "art-original", "art-convert", "art-format", "art-compare", "art-edge", "art-quality", "cancel-resize", "apply-resize"],
    "batch-art": ["batch-panel", "set-total", "image-well", "sidebar-cover"],
    rename: ["batch-panel", "rename", "stage-batch", "batch-input"],
    review: ["review-scroll", "copy-folder", "write"],
    drafts: ["draft-scroll", "open-draft-0", "discard-draft-0"],
    retry: ["draft-warning", "draft-stay", "draft-retry", "draft-abandon"],
    convert: ["my-presets","preset-everyday","preset-efficient","preset-compatible","preset-archive","preset-studio","size-efficient","size-everyday","advice","estimate","format", "quality", "pattern", "job-0", "destination"],
    "lossless-review": ["format", "destination", "job-0", "allow-lossless-once"],
    "save-preset": ["edit-preset","preset-name","cancel-preset","confirm-preset"],
    collision: ["queue-problem", "pattern", "format", "destination"],
    history: ["history", "back"],
    updates: ["update-toast", "download-update", "update-notes", "update-close", "track-0", "graph"],
    help: ["help-scroll", "guide"],
    empty: ["welcome", "open", "demo"],
    recent: ["welcome", "open", "demo", "favorites-0", "recent-0", "recent-4"],
};
const sizes = [[970, 660, "light", 1], [1440, 900, "dark", 2]];
const both = [...sizes, [970, 660, "dark", 1], [1440, 900, "light", 2]];
const core = new Set(["album", "inline", "spectrum", "table", "compare"]);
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
    const fields = {
        album: ["tag-TITLE", "tag-TRACKTOTAL", "search"],
        inline: ["inline"],
        rename: ["batch-input"],
        convert: ["pattern"],
        "save-preset": ["preset-name"],
    };
    if (fields[name]) checkSurface(image, nodes, width, height, scale, fields[name]);
    if (name === "convert") {
        assert.match(nodes.get("preset-everyday").label, /AAC · 256 kbps/);
        assert.match(nodes.get("size-everyday").text, /≈ [0-9.]+ MB/);
        assert.match(nodes.get("size-efficient").text, /≈ [0-9.]+ MB/);
        for (const id of ["compatible", "archive"]) {
            assert.equal(nodes.get("size-" + id).text, "Varies");
        }
    }
    if (name === "bandwidth") {
        assert.match(nodes.get("graph-a-readout").text, /Hatched above 22\.05 kHz/);
        assert.match(nodes.get("graph-readout").text, /Opus limit · 20 kHz/);
        for (const key of ["graph-a-readout", "graph-readout"]) {
            const node = nodes.get(key);
            assert(node.textSize[0] <= node.rect[2] + 1, "Clipped frequency guide");
        }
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

// Sample the unused right edge of populated and empty inputs, inside the
// rounded border. Unlike the browser behind them the interiors are flat.
function checkSurface(image, nodes, width, height, scale, keys) {
    const stride = width * scale;
    const raw = spawnSync("ffmpeg", ["-v", "error", "-nostdin", "-i", image,
        "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"],
        {maxBuffer: stride * height * scale * 3 + 1, timeout: 30000});
    assert.equal(raw.status, 0, String(raw.stderr));
    const colors = (x, y, w, h) => {
        const values = new Set();
        for (let j = Math.ceil(y * scale); j < (y + h) * scale; j++) {
            for (let i = Math.ceil(x * scale); i < (x + w) * scale; i++) {
                values.add(raw.stdout.readUIntBE(3 * (j * stride + i), 3));
            }
        }
        return values.size;
    };
    for (const key of keys) {
        const [x, y, w, h] = nodes.get(key).rect;
        assert.equal(colors(x + w - 8, y + 7, 4, h - 14), 1, "Texture inside " + key);
    }
    const sidebar = nodes.get("sidebar");
    if (sidebar) {
        const [x, y, , h] = sidebar.rect;
        assert(colors(x + 25, y + h - 110, 30, 30) > 3, "Missing browser texture");
    }
}

// The generated cover has a large orange disc. Catch a displaced texture
// even if layout bounds are correct when all transitions have settled.
function checkPaneFrames() {
    const script = path.join(scratch, "panes.json");
    const strip = path.join(scratch, "panes.png");
    const sequence = ["side", "inspect", "side", "inspect"];
    fs.writeFileSync(script, JSON.stringify(sequence.map((key, i) =>
        ({t: 0.05 + i * 0.14, type: "tap", key}))));
    const w = 970, h = 660, frames = 38;
    run(["--scene", "batch-art", "--size", w + "x" + h, "--scale", "1",
        "--theme", "dark", "--script", script, "--frames", String(frames),
        "--every", "1", "--strip", strip]);
    const png = fs.readFileSync(strip);
    const width = png.readUInt32BE(16), height = png.readUInt32BE(20);
    const columns = (width + 4) / (w + 4);
    assert(Number.isInteger(columns) && columns > 0 && height >= Math.ceil(frames / columns) * h);
    const raw = spawnSync("ffmpeg", ["-nostdin", "-v", "error", "-i", strip, "-pix_fmt", "rgb24",
        "-f", "rawvideo", "pipe:1"], {maxBuffer: 3 * width * height + 1, timeout: 30000});
    assert.equal(raw.status, 0, String(raw.stderr));
    const pixels = raw.stdout;
    const visible = new Set();
    for (let frame = 0; frame < frames; frame++) {
        const x0 = (frame % columns) * (w + 4), y0 = Math.floor(frame / columns) * (h + 4);
        const counts = [0, 0, 0];
        for (let y = 80; y < 545; y += 2) {
            for (let x = 0; x < w; x += 2) {
                const i = ((y0 + y) * width + x0 + x) * 3;
                if (pixels[i] > 193 && pixels[i+1] < 142 && pixels[i+2] < 92) {
                    counts[x < 240 ? 0 : x > 700 ? 2 : 1]++;
                }
            }
        }
        assert(counts[1] < 100, "Artwork leaked into the center on frame " + frame);
        visible.add(Number(counts[0] > 100) + 2 * Number(counts[2] > 100));
    }
    assert.equal(visible.size, 4, "Expected both panes to open and close independently");
    console.log(frames + " rendered pane transition frames passed");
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
    checkPaneFrames();
    const figures = [];
    let count = 0;
    for (const name of names) {
        for (const size of core.has(name) ? both : sizes) {
            count++;
            try {
                figures.push(capture(name, ...size));
            } catch (e) {
                console.error(name, size[2], e.message);
                process.exitCode = 1;
            }
        }
    }
    if (!process.exitCode) gallery(figures);
    console.log(figures.length + "/" + count + " views passed");
} finally {
    fs.rmSync(scratch, {recursive:true, force:true});
}
