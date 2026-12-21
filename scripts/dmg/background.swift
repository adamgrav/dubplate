// Print the sleeve at both Finder resolutions. Finder supplies the icons and their titles.
import AppKit

let version = CommandLine.arguments[1]
let fonts = URL(fileURLWithPath: CommandLine.arguments[2])
let output = URL(fileURLWithPath: CommandLine.arguments[3])
let fontURL = fonts.appendingPathComponent("Inter-SemiBold.ttf")
CTFontManagerRegisterFontsForURL(fontURL as CFURL, .process, nil)

typealias F = CGFloat
func color(_ n: Int) -> NSColor {
  NSColor(srgbRed: F(n >> 16) / 255, green: F(n >> 8 & 255) / 255, blue: F(n & 255) / 255, alpha: 1)
}
let paper = color(0x092e34)
let night = color(0x051f24)
let orange = color(0xff5930)

func ring(_ x: F, _ y: F, _ r: F, _ width: F, _ ink: NSColor, _ start: F = 0, _ end: F = 360) {
  let path = NSBezierPath()
  path.appendArc(withCenter: .init(x: x, y: y), radius: r, startAngle: start, endAngle: end)
  ink.setStroke()
  path.lineWidth = width
  path.stroke()
}
func label(
  _ text: String, _ x: F, _ y: F, _ size: F, _ ink: NSColor, _ kern: F, stamp: Bool = false
) {
  let font =
    stamp
    ? NSFont.monospacedSystemFont(ofSize: size, weight: .medium)
    : NSFont(name: "Inter-SemiBold", size: size)!
  let s = NSAttributedString(
    string: text, attributes: [.font: font, .foregroundColor: ink, .kern: kern])
  s.draw(at: .init(x: stamp ? x - s.size().width : x, y: y - s.size().height / 2))
}
func printSleeve() {
  paper.setFill()
  NSRect(x: 0, y: -84, width: 660, height: 454).fill()
  for k in 0..<126 {
    let major = k % 12 == 0
    ring(
      330, 180, F(k) * 4 + 102, major ? 1 : 0.65,
      color(0x6bb2a4).withAlphaComponent(major ? 0.26 : 0.15))
  }
  let center = NSPoint(x: 330, y: 180)
  NSGradient(colors: [paper, paper.withAlphaComponent(0.94), paper.withAlphaComponent(0)])!.draw(
    fromCenter: center, radius: 68, toCenter: center, radius: 298,
    options: .drawsBeforeStartingLocation)
  NSGraphicsContext.saveGraphicsState()
  let header = NSRect(x: 0, y: 262, width: 660, height: 108)
  NSBezierPath(rect: header).addClip()
  night.setFill()
  header.fill()
  for k in 0..<60 {
    ring(579, 276, 191 + 4 * F(k), 0.8, color(0x80b9ab).withAlphaComponent(0.27 - F(k) * 0.0045))
  }
  orange.setFill()
  NSBezierPath(ovalIn: NSRect(x: 390, y: 87, width: 378, height: 378)).fill()
  for radius in [195, 305] {
    for start: F in [-104, 76] {
      ring(579, 276, F(radius) * 300 / 688, 47 * 300 / 688, night, start, start + 148)
    }
  }
  night.setFill()
  NSBezierPath(ovalIn: NSRect(x: 554, y: 251, width: 50, height: 50)).fill()
  NSGraphicsContext.restoreGraphicsState()
  let cream = color(0xfff2d6)
  // Finder uses black text over picture backgrounds even in dark mode.
  cream.setFill()
  for x: F in [184, 476] {
    NSBezierPath(
      roundedRect: NSRect(x: x - 67, y: 87, width: 134, height: 28), xRadius: 6, yRadius: 6
    ).fill()
  }
  label("Dubplate", 32, 319, 49, cream, -2.5)
  color(0x71948b).setFill()
  NSRect(x: 33, y: 72, width: 594, height: 1).fill()
  label("Drag Dubplate to Applications to install.", 33, 38, 15, cream, -0.32)
  label("DP  /  " + version, 626, 38, 12, color(0xff8964), 0.4, stamp: true)
  color(0xff714b).setStroke()
  for x: F in [312, 331, 350] {
    let p = NSBezierPath()
    p.move(to: .init(x: x - 6, y: 187))
    p.line(to: .init(x: x + 6, y: 175))
    p.line(to: .init(x: x - 6, y: 163))
    p.lineWidth = 4
    p.lineCapStyle = .round
    p.lineJoinStyle = .round
    p.stroke()
  }
}
for scale in 1...2 {
  let width = 660 * scale
  let height = 454 * scale
  let image = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height, bitsPerSample: 8,
    samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0,
    bitsPerPixel: 32)!
  NSGraphicsContext.saveGraphicsState()
  NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)!
  NSGraphicsContext.current!.cgContext.scaleBy(x: F(scale), y: F(scale))
  // Reserve space for Finder’s title, path and status bars even when all are visible.
  NSGraphicsContext.current!.cgContext.translateBy(x: 0, y: 84)
  printSleeve()
  NSGraphicsContext.current!.cgContext.flush()
  NSGraphicsContext.restoreGraphicsState()
  // Deterministic paper grain.
  var seed: UInt32 = 13
  let data = image.bitmapData!
  for y in 0..<height {
    for x in 0..<width {
      seed = 1_664_525 &* seed &+ 1_013_904_223
      let noise = Int(seed >> 24) % 13 - 6
      for channel in 0..<3 {
        let i = y * image.bytesPerRow + x * 4 + channel
        data[i] = UInt8(clamping: Int(data[i]) + noise)
      }
    }
  }
  try image.representation(using: .png, properties: [:])!.write(
    to: output.appendingPathComponent("sleeve-\(scale).png"))
}
