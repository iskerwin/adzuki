// The app's icon, an adzuki bean: icon.swift OUT.iconset
import AppKit

let out = CommandLine.arguments[1]
try FileManager.default.createDirectory(atPath: out, withIntermediateDirectories: true)
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let n = size * scale, s = CGFloat(n) / 1024
        let r = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: n, pixelsHigh: n, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
            isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: r)
        let c = NSGraphicsContext.current!.cgContext
        c.scaleBy(x: s, y: s)
        NSColor(red: 0.98, green: 0.965, blue: 0.94, alpha: 1).setFill()
        NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 186, yRadius: 186).fill()
        c.translateBy(x: 512, y: 512)
        c.rotate(by: .pi / 5)
        let bean = NSBezierPath(roundedRect: NSRect(x: -290, y: -195, width: 580, height: 390), xRadius: 195, yRadius: 195)
        NSGradient(
            starting: NSColor(red: 0.62, green: 0.13, blue: 0.14, alpha: 1),
            ending: NSColor(red: 0.42, green: 0.06, blue: 0.08, alpha: 1))!.draw(in: bean, angle: -90)
        NSColor(red: 0.98, green: 0.94, blue: 0.88, alpha: 1).setFill()
        NSBezierPath(roundedRect: NSRect(x: -110, y: 118, width: 220, height: 38), xRadius: 19, yRadius: 19).fill()
        let name = scale == 1 ? "icon_\(size)x\(size).png" : "icon_\(size)x\(size)@2x.png"
        try r.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: "\(out)/\(name)"))
    }
}
