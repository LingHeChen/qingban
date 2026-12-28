// Finder draws the application and Applications link on top of this artwork.
import AppKit

let output = URL(fileURLWithPath: CommandLine.arguments[1])
let minimum = CommandLine.arguments[2]
let width = Int(CommandLine.arguments[3])!, height = Int(CommandLine.arguments[4])!

func color(_ rgb: Int) -> NSColor {
    NSColor(srgbRed: CGFloat(rgb >> 16) / 255, green: CGFloat((rgb >> 8) & 255) / 255,
            blue: CGFloat(rgb & 255) / 255, alpha: 1)
}

for scale in [1, 2] {
    let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: width * scale,
        pixelsHigh: height * scale, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
        isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    let context = NSGraphicsContext(bitmapImageRep: bitmap)!
    NSGraphicsContext.current = context
    context.cgContext.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
    let rect = NSRect(x: 0, y: 0, width: width, height: height)
    NSGradient(starting: color(0xF4FAF8), ending: color(0xFFFFFF))!.draw(in: rect, angle: 90)

    func center(_ text: String, y: CGFloat, size: CGFloat, weight: NSFont.Weight, ink: Int) {
        let a = NSAttributedString(string: text, attributes: [
            .font: NSFont.systemFont(ofSize: size, weight: weight), .foregroundColor: color(ink)
        ])
        a.draw(at: NSPoint(x: ((rect.width - a.size().width) / 2).rounded(),
                           y: (rect.height - y - a.size().height / 2).rounded()))
    }
    center("安装轻办", y: 37, size: 22, weight: .semibold, ink: 0x123D36)
    center("将「轻办」拖到右侧的应用程序文件夹", y: 68, size: 14, weight: .regular, ink: 0x506461)
    let arrow = NSBezierPath()
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    arrow.lineWidth = 3
    let mid = rect.height - 156
    arrow.move(to: NSPoint(x: 247, y: mid))
    arrow.line(to: NSPoint(x: 313, y: mid))
    arrow.move(to: NSPoint(x: 301, y: mid + 12))
    arrow.line(to: NSPoint(x: 313, y: mid))
    arrow.line(to: NSPoint(x: 301, y: mid - 12))
    color(0x087D69).setStroke()
    arrow.stroke()
    center("Apple 芯片   ·   macOS \(minimum) 或更高版本",
           y: rect.height - 35, size: 12, weight: .regular, ink: 0x627975)
    context.flushGraphics()
    let name = scale == 1 ? "Install.png" : "Install@2x.png"
    try bitmap.representation(using: .png, properties: [:])!.write(to: output.appendingPathComponent(name))
}
