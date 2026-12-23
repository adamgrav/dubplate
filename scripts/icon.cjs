const fs = require("fs"),
  z = require("zlib");
fs.mkdirSync("desktop/assets/icons/App.iconset", { recursive: true });
function chunk(name, data) {
  const b = Buffer.alloc(data.length + 12);
  b.writeUInt32BE(data.length);
  b.write(name, 4);
  data.copy(b, 8);
  b.writeUInt32BE(z.crc32(b.subarray(4, -4)), b.length - 4);
  return b;
}
for (const size of [16, 32, 128, 256, 512])
  for (const scale of [1, 2]) {
    const n = size * scale,
      d = Buffer.alloc(n * (4 * n + 1)),
      h = Buffer.alloc(13);
    h.writeUInt32BE(n);
    h.writeUInt32BE(n, 4);
    h.set([8, 6], 8);
    // A2. Work in the SVG's 1024-unit grid and retain Dubplate's Dock inset.
    const tiny = n === 16;
    const grooves = tiny ? [289] : n === 32 ? [200, 310] : [195, 305];
    const halfWidth = (tiny ? 61 : n === 32 ? 38 : 29) / 2;
    const samples = n <= 64 ? 16 : 4;
    const step = 1024 / (0.87 * n);
    const gap = Math.sin(16 * Math.PI / 180);
    for (let y = 0; y < n; y++) {
      for (let x = 0; x < n; x++) {
        let covered = 0, red = 0;
        for (let sy = 0; sy < samples; sy++) {
          const v = (y + (sy + 0.5) / samples - n / 2) * step;
          for (let sx = 0; sx < samples; sx++) {
            const u = (x + (sx + 0.5) / samples - n / 2) * step;
            // Continuous corners approximating the vector tile.
            const a = Math.max(0, Math.abs(u) - 205) / 307;
            const b = Math.max(0, Math.abs(v) - 205) / 307;
            if (a ** 2.45 + b ** 2.45 > 1) continue;
            covered++;
            const r = Math.sqrt(u*u + v*v);
            if (r > (tiny ? 426 : 406) || r < (tiny ? 71 : 58)) continue;
            const cross = Math.abs(u * Math.sqrt(0.75) + v * 0.5);
            if (cross > gap * r && grooves.some(g => Math.abs(r - g) < halfWidth)) continue;
            red++;
          }
        }
        if (!covered) continue;
        const f = red / covered;
        const i = y * (4 * n + 1) + 1 + 4 * x;
        d.set([Math.round(255-3*f), Math.round(237-162*f), Math.round(197-164*f),
          Math.round(255*covered/(samples*samples))], i);
      }
    }
    let png = Buffer.concat([
      Buffer.from("89504e470d0a1a0a", "hex"),
      chunk("IHDR", h),
      chunk("IDAT", z.deflateSync(d)),
      chunk("IEND", Buffer.alloc(0)),
    ]);
    fs.writeFileSync(
      "desktop/assets/icons/App.iconset/icon_" +
        size +
        "x" +
        size +
        (scale === 2 ? "@2x" : "") +
        ".png",
      png,
    );
    if (n === 128) fs.writeFileSync("desktop/assets/icons/icon.png", png);
  }
// Wrap the PNG representations in an Apple icon container.
const entries = ["icp4", "icp5", "icp6", "ic07", "ic08", "ic09", "ic10"].map(
  (kind, i) => {
    const dim = 16 << i;
    const base = dim === 64 ? 32 : dim === 1024 ? 512 : dim;
    const data = fs.readFileSync(
      "desktop/assets/icons/App.iconset/icon_" +
        base +
        "x" +
        base +
        (base !== dim ? "@2x" : "") +
        ".png",
    );
    const header = Buffer.alloc(8);
    header.write(kind);
    header.writeUInt32BE(data.length + 8, 4);
    return Buffer.concat([header, data]);
  },
);
const icon = Buffer.concat([Buffer.alloc(8), ...entries]);
icon.write("icns");
icon.writeUInt32BE(icon.length, 4);
fs.writeFileSync("desktop/assets/icons/App.icns", icon);
// Windows reads the same PNG representations from an ICO directory.
const sizes = [16, 32, 64, 128, 256];
const images = sizes.map(dim =>
  fs.readFileSync(
    "desktop/assets/icons/App.iconset/icon_" +
      (dim === 64 ? "32x32@2x" : dim + "x" + dim) +
      ".png",
  ),
);
const directory = Buffer.alloc(6 + 16 * sizes.length);
directory.writeUInt16LE(1, 2);
directory.writeUInt16LE(sizes.length, 4);
let offset = directory.length;
sizes.forEach((dim, i) => {
  const at = 6 + 16 * i;
  // A byte holds each dimension, so 256 is written as zero.
  directory.writeUInt8(dim % 256, at);
  directory.writeUInt8(dim % 256, at + 1);
  directory.writeUInt16LE(1, at + 4);
  directory.writeUInt16LE(32, at + 6);
  directory.writeUInt32LE(images[i].length, at + 8);
  directory.writeUInt32LE(offset, at + 12);
  offset += images[i].length;
});
fs.writeFileSync("desktop/assets/icons/App.ico", Buffer.concat([directory, ...images]));
