// Makes the arrow between the app and Applications in the disk image: swift dmg-arrow.swift <file>
// It is an empty file with its own icon, not part of a background picture: Finder can ignore the background
// (seen on macOS 15.8, even for a layout Finder saved itself), but it does show icons where they were put.
import AppKit

guard CommandLine.arguments.count == 2 else { exit(1) }
let path = CommandLine.arguments[1]
let icon = NSImage(size: NSSize(width: 512, height: 512))
for pixels in [128, 256, 512, 1024] {
    guard let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
    ), let context = NSGraphicsContext(bitmapImageRep: bitmap) else { exit(1) }
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = context
    let transform = NSAffineTransform()
    transform.scale(by: CGFloat(pixels) / 128)
    transform.concat()
    let arrow = NSBezierPath()
    arrow.move(to: NSPoint(x: 8, y: 64))
    arrow.line(to: NSPoint(x: 118, y: 64))
    arrow.move(to: NSPoint(x: 90, y: 92))
    arrow.line(to: NSPoint(x: 118, y: 64))
    arrow.line(to: NSPoint(x: 90, y: 36))
    arrow.lineWidth = 9
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    NSColor(srgbRed: 0.184, green: 0.42, blue: 1.0, alpha: 1).setStroke()
    arrow.stroke()
    NSGraphicsContext.restoreGraphicsState()
    icon.addRepresentation(bitmap)
}
guard FileManager.default.createFile(atPath: path, contents: Data()),
      NSWorkspace.shared.setIcon(icon, forFile: path, options: []) else { exit(1) }
