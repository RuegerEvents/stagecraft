import AppKit

let beam = CommandLine.arguments[1] == "BeamCraft"
let folder = URL(fileURLWithPath: CommandLine.arguments[2])
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
let symbol = NSImage(systemSymbolName: beam ? "light.beacon.max.fill" : "slider.horizontal.3", accessibilityDescription: nil)!
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let n = size * scale
        let image = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: n, pixelsHigh: n, bitsPerSample: 8,
            samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)
        let factor = CGFloat(n) / 1024
        NSGraphicsContext.current!.cgContext.scaleBy(x: factor, y: factor)
        let tile = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 185, yRadius: 185)
        NSGradient(starting: beam ? .systemOrange : .systemTeal, ending: beam ? .systemRed : .systemBlue)!.draw(in: tile, angle: -70)
        let width: CGFloat = 540
        let height = width * symbol.size.height / symbol.size.width
        let rect = NSRect(x: 242, y: (1024 - height)/2, width: width, height: height)
        NSAppearance(named: .darkAqua)!.performAsCurrentDrawingAppearance { symbol.draw(in: rect) }
        NSGraphicsContext.restoreGraphicsState()
        let suffix = scale == 2 ? "@2x" : ""
        try image.representation(using: .png, properties: [:])!.write(to: folder.appendingPathComponent("icon_\(size)x\(size)\(suffix).png"))
    }
}
