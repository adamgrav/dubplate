const fs = require("fs"),
  z = require("zlib");
fs.mkdirSync("icons/App.iconset", { recursive: true });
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
    for (let y = 0; y < n; y++)
      for (let x = 0; x < n; x++) {
        const a = (x + 0.5) / n - 0.5,
          b = (y + 0.5) / n - 0.5,
          i = y * (4 * n + 1) + 1 + 4 * x;
        if (
          Math.hypot(
            Math.max(0, Math.abs(a) - 0.24),
            Math.max(0, Math.abs(b) - 0.24),
          ) > 0.195
        )
          continue;
        let orange = [0.075, 0.17, 0.265, 0.14, 0.205, 0.09].some(
          (v, j) =>
            Math.hypot(
              a - 0.094 * (j - 2.5),
              Math.max(0, Math.abs(b) - v + 0.03),
            ) < 0.032,
        );
        d.set(orange ? [255, 102, 57, 255] : [30, 32, 35, 255], i);
      }
    let png = Buffer.concat([
      Buffer.from("89504e470d0a1a0a", "hex"),
      chunk("IHDR", h),
      chunk("IDAT", z.deflateSync(d)),
      chunk("IEND", Buffer.alloc(0)),
    ]);
    fs.writeFileSync(
      "icons/App.iconset/icon_" +
        size +
        "x" +
        size +
        (scale === 2 ? "@2x" : "") +
        ".png",
      png,
    );
    if (n === 128) fs.writeFileSync("icons/icon.png", png);
  }
// Wrap the PNG representations in an Apple icon container.
const entries = ["icp4", "icp5", "icp6", "ic07", "ic08", "ic09", "ic10"].map(
  (kind, i) => {
    const dim = 16 << i;
    const base = dim === 64 ? 32 : dim === 1024 ? 512 : dim;
    const data = fs.readFileSync(
      "icons/App.iconset/icon_" +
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
fs.writeFileSync("icons/App.icns", icon);
