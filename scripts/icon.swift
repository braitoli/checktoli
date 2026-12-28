// Vẽ biểu tượng app (chạy: swift scripts/icon.swift), tạo assets/AppIcon.icns.
import AppKit

let set = URL(fileURLWithPath: "assets/AppIcon.iconset")
try! FileManager.default.createDirectory(at: set, withIntermediateDirectories: true)

func draw(_ px: Int) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let s = CGFloat(px) / 1024
    func r(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ radius: CGFloat) -> NSBezierPath {
        NSBezierPath(roundedRect: NSRect(x: x * s, y: y * s, width: w * s, height: h * s), xRadius: radius * s, yRadius: radius * s)
    }
    let tile = r(100, 100, 824, 824, 186)
    NSGradient(starting: NSColor(srgbRed: 0.05, green: 0.33, blue: 0.78, alpha: 1),
               ending: NSColor(srgbRed: 0.24, green: 0.66, blue: 0.98, alpha: 1))!.draw(in: tile, angle: 90)
    // Máy tính xách tay
    NSColor.white.setFill()
    r(232, 390, 560, 370, 34).fill()
    NSColor(srgbRed: 0.07, green: 0.20, blue: 0.42, alpha: 1).setFill()
    r(260, 418, 504, 314, 14).fill()
    NSColor.white.setFill()
    r(170, 318, 684, 52, 26).fill()
    // Dấu kiểm
    let tick = NSBezierPath()
    tick.move(to: NSPoint(x: 392 * s, y: 572 * s))
    tick.line(to: NSPoint(x: 478 * s, y: 492 * s))
    tick.line(to: NSPoint(x: 636 * s, y: 662 * s))
    tick.lineWidth = 62 * s
    tick.lineCapStyle = .round
    tick.lineJoinStyle = .round
    NSColor(srgbRed: 0.30, green: 0.87, blue: 0.45, alpha: 1).setStroke()
    tick.stroke()
    return rep.representation(using: .png, properties: [:])!
}

for size in [16, 32, 128, 256, 512] {
    try! draw(size).write(to: set.appendingPathComponent("icon_\(size)x\(size).png"))
    try! draw(size * 2).write(to: set.appendingPathComponent("icon_\(size)x\(size)@2x.png"))
}
