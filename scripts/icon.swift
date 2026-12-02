// Draws the app icon into assets/AppIcon.icns (and docs/icon.png for the README): a dark macOS squircle with a
// white voice waveform.
// Run from the project root: swift scripts/icon.swift
import AppKit

func draw(_ px: Int) -> Data {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let s = CGFloat(px) / 1024 // everything below is on Apple's 1024 grid

    // Body: the 824 squircle of the macOS icon grid, with its drop shadow.
    let body = NSRect(x: 100 * s, y: 100 * s, width: 824 * s, height: 824 * s)
    let shape = NSBezierPath(roundedRect: body, xRadius: 185 * s, yRadius: 185 * s)
    NSGraphicsContext.saveGraphicsState()
    let shadow = NSShadow()
    shadow.shadowColor = NSColor(white: 0, alpha: 0.35)
    shadow.shadowBlurRadius = 24 * s
    shadow.shadowOffset = NSSize(width: 0, height: -10 * s)
    shadow.set()
    NSColor.black.setFill()
    shape.fill()
    NSGraphicsContext.restoreGraphicsState()

    NSGraphicsContext.saveGraphicsState()
    shape.addClip()
    NSGradient(colors: [NSColor(white: 0.20, alpha: 1), NSColor(white: 0.04, alpha: 1)])!.draw(in: body, angle: -90)
    // Soft light from above, no visible edge.
    NSGradient(colors: [NSColor(white: 1, alpha: 0.09), NSColor(white: 1, alpha: 0)])!
        .draw(in: NSRect(x: body.minX, y: body.midY, width: body.width, height: body.height / 2), angle: -90)

    // Waveform.
    let heights: [CGFloat] = [0.30, 0.58, 0.82, 1.0, 0.70, 0.48, 0.26]
    let barW: CGFloat = 46, gap: CGFloat = 36, maxH: CGFloat = 400
    let total = CGFloat(heights.count) * barW + CGFloat(heights.count - 1) * gap
    let glow = NSShadow()
    glow.shadowColor = NSColor(white: 1, alpha: 0.22)
    glow.shadowBlurRadius = 36 * s
    glow.shadowOffset = .zero
    for (i, k) in heights.enumerated() {
        let h = maxH * k
        let r = NSRect(x: (512 - total / 2 + CGFloat(i) * (barW + gap)) * s, y: (512 - h / 2) * s,
                       width: barW * s, height: h * s)
        let bar = NSBezierPath(roundedRect: r, xRadius: barW / 2 * s, yRadius: barW / 2 * s)
        NSGraphicsContext.saveGraphicsState()
        glow.set()
        NSColor.white.setFill()
        bar.fill()
        NSGraphicsContext.restoreGraphicsState()
        NSGradient(colors: [NSColor(white: 1, alpha: 1), NSColor(white: 0.86, alpha: 1)])!.draw(in: bar, angle: -90)
    }
    NSGraphicsContext.restoreGraphicsState()

    // Hairline edge.
    let edge = NSBezierPath(roundedRect: body.insetBy(dx: 1 * s, dy: 1 * s), xRadius: 184 * s, yRadius: 184 * s)
    edge.lineWidth = 2 * s
    NSColor(white: 1, alpha: 0.12).setStroke()
    edge.stroke()

    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])!
}

let fm = FileManager.default
let set = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("AppIcon.iconset")
try? fm.removeItem(at: set)
try! fm.createDirectory(at: set, withIntermediateDirectories: true)
for base in [16, 32, 128, 256, 512] {
    try! draw(base).write(to: set.appendingPathComponent("icon_\(base)x\(base).png"))
    try! draw(base * 2).write(to: set.appendingPathComponent("icon_\(base)x\(base)@2x.png"))
}
try! draw(256).write(to: URL(fileURLWithPath: "docs/icon.png")) // for the README
let p = Process()
p.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
p.arguments = ["-c", "icns", set.path, "-o", "assets/AppIcon.icns"]
try! p.run()
p.waitUntilExit()
precondition(p.terminationStatus == 0, "iconutil failed")
print("assets/AppIcon.icns, docs/icon.png")
