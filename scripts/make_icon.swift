#!/usr/bin/env swift
// Renders the TheoryBox app icon at 1024x1024 and exports icon.png.
// Usage: swift scripts/make_icon.swift
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let size = 1024
let colorSpace = CGColorSpace(name: CGColorSpace.sRGB)!
let ctx = CGContext(
    data: nil,
    width: size,
    height: size,
    bitsPerComponent: 8,
    bytesPerRow: 0,
    space: colorSpace,
    bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
)!

func color(_ hex: UInt32, _ alpha: CGFloat = 1) -> CGColor {
    let r = CGFloat((hex >> 16) & 0xff) / 255
    let g = CGFloat((hex >> 8) & 0xff) / 255
    let b = CGFloat(hex & 0xff) / 255
    return CGColor(srgbRed: r, green: g, blue: b, alpha: alpha)
}

func gradient(_ colors: [CGColor], _ locations: [CGFloat]) -> CGGradient {
    CGGradient(colorsSpace: colorSpace, colors: colors as CFArray, locations: locations)!
}

// MARK: - Icon body (macOS-style rounded square with transparent margin)

let bodyRect = CGRect(x: 92, y: 92, width: 840, height: 840)
let bodyPath = CGPath(roundedRect: bodyRect, cornerWidth: 190, cornerHeight: 190, transform: nil)

ctx.saveGState()
ctx.addPath(bodyPath)
ctx.clip()

// Base vertical gradient: deep navy at top to near-black at bottom.
ctx.drawLinearGradient(
    gradient([color(0x1c2740), color(0x0d1017)], [0, 1]),
    start: CGPoint(x: 512, y: 932),
    end: CGPoint(x: 512, y: 92),
    options: []
)

// Soft blue-violet glow behind the note.
ctx.drawRadialGradient(
    gradient([color(0x6d8cff, 0.42), color(0x6d8cff, 0.0)], [0, 1]),
    startCenter: CGPoint(x: 560, y: 700),
    startRadius: 0,
    endCenter: CGPoint(x: 560, y: 700),
    endRadius: 520,
    options: []
)

// Subtle cool glow bottom-left for depth.
ctx.drawRadialGradient(
    gradient([color(0x4ade80, 0.12), color(0x4ade80, 0.0)], [0, 1]),
    startCenter: CGPoint(x: 230, y: 210),
    startRadius: 0,
    endCenter: CGPoint(x: 230, y: 210),
    endRadius: 360,
    options: []
)

// MARK: - Musical note above the keyboard

let notePath = CGMutablePath()
func ellipse(_ path: CGMutablePath, cx: CGFloat, cy: CGFloat, rx: CGFloat, ry: CGFloat, angle: CGFloat) {
    let transform = CGAffineTransform(translationX: cx, y: cy).rotated(by: angle)
    path.addEllipse(in: CGRect(x: -rx, y: -ry, width: rx * 2, height: ry * 2), transform: transform)
}

// Two slanted note heads.
ellipse(notePath, cx: 398, cy: 612, rx: 56, ry: 41, angle: -0.30)
ellipse(notePath, cx: 602, cy: 662, rx: 56, ry: 41, angle: -0.30)
// Stems.
notePath.addRect(CGRect(x: 438, y: 616, width: 22, height: 206))
notePath.addRect(CGRect(x: 642, y: 666, width: 22, height: 206))
// Beam connecting the stem tops.
notePath.move(to: CGPoint(x: 438, y: 786))
notePath.addLine(to: CGPoint(x: 664, y: 840))
notePath.addLine(to: CGPoint(x: 664, y: 878))
notePath.addLine(to: CGPoint(x: 438, y: 824))
notePath.closeSubpath()

ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -8), blur: 34, color: color(0x6d8cff, 0.55))
ctx.addPath(notePath)
ctx.clip()
ctx.drawLinearGradient(
    gradient([color(0xdbe4ff), color(0x86a0ff), color(0x6d8cff)], [0, 0.55, 1]),
    start: CGPoint(x: 520, y: 894),
    end: CGPoint(x: 520, y: 570),
    options: []
)
ctx.restoreGState()

// MARK: - Piano keyboard

let kbRect = CGRect(x: 182, y: 224, width: 660, height: 272)
let kbPath = CGPath(roundedRect: kbRect, cornerWidth: 48, cornerHeight: 48, transform: nil)
let keyWidth = kbRect.width / 7

ctx.saveGState()
// Drop shadow under the keyboard.
ctx.setShadow(offset: CGSize(width: 0, height: -16), blur: 46, color: color(0x000000, 0.55))
ctx.setFillColor(color(0xe8ecf4))
ctx.addPath(kbPath)
ctx.fillPath()
ctx.restoreGState()

ctx.saveGState()
ctx.addPath(kbPath)
ctx.clip()

// White-key body gradient.
ctx.addPath(kbPath)
ctx.clip()
ctx.drawLinearGradient(
    gradient([color(0xfbfcff), color(0xe4e9f2), color(0xd5dce8)], [0, 0.55, 1]),
    start: CGPoint(x: 512, y: 496),
    end: CGPoint(x: 512, y: 224),
    options: []
)

// Highlighted key: third white key (E) glows indigo.
let blueRect = CGRect(x: kbRect.minX + keyWidth * 2, y: kbRect.minY, width: keyWidth, height: kbRect.height)
ctx.saveGState()
ctx.clip(to: blueRect)
ctx.setShadow(offset: CGSize(width: 0, height: 0), blur: 26, color: color(0x6d8cff, 0.9))
ctx.addPath(kbPath)
ctx.clip()
ctx.drawLinearGradient(
    gradient([color(0xa6b9ff), color(0x6d8cff), color(0x5676f0)], [0, 0.5, 1]),
    start: CGPoint(x: 417, y: 496),
    end: CGPoint(x: 417, y: 224),
    options: []
)
ctx.restoreGState()

// White key separators.
ctx.setStrokeColor(color(0x10141d, 0.35))
ctx.setLineWidth(5)
for i in 1..<7 {
    let x = kbRect.minX + keyWidth * CGFloat(i)
    ctx.move(to: CGPoint(x: x, y: kbRect.minY + 4))
    ctx.addLine(to: CGPoint(x: x, y: kbRect.maxY - 20))
}
ctx.strokePath()

// Black keys (C#, D#, F#, G#, A# pattern).
let blackWidth: CGFloat = 56
let blackHeight: CGFloat = 162
let blackIndices: [Int] = [0, 1, 3, 4, 5]
for i in blackIndices {
    let boundaryX = kbRect.minX + keyWidth * CGFloat(i + 1)
    let rect = CGRect(x: boundaryX - blackWidth / 2, y: kbRect.maxY - blackHeight, width: blackWidth, height: blackHeight)
    let path = CGPath(roundedRect: rect, cornerWidth: 18, cornerHeight: 18, transform: nil)
    ctx.saveGState()
    ctx.setShadow(offset: CGSize(width: 0, height: -8), blur: 14, color: color(0x000000, 0.45))
    ctx.addPath(path)
    ctx.setFillColor(color(0x11151d))
    ctx.fillPath()
    ctx.restoreGState()

    ctx.saveGState()
    ctx.addPath(path)
    ctx.clip()
    ctx.drawLinearGradient(
        gradient([color(0x2a3242), color(0x151a24), color(0x0a0d13)], [0, 0.4, 1]),
        start: CGPoint(x: rect.midX, y: rect.maxY),
        end: CGPoint(x: rect.midX, y: rect.minY),
        options: []
    )
    ctx.restoreGState()
}

// Subtle top gloss on the keyboard.
ctx.drawLinearGradient(
    gradient([color(0xffffff, 0.16), color(0xffffff, 0.0)], [0, 1]),
    start: CGPoint(x: 512, y: 496),
    end: CGPoint(x: 512, y: 420),
    options: []
)
ctx.restoreGState()

// MARK: - Inner rim highlight

ctx.saveGState()
ctx.addPath(CGPath(roundedRect: bodyRect.insetBy(dx: 4, dy: 4), cornerWidth: 186, cornerHeight: 186, transform: nil))
ctx.setStrokeColor(color(0xffffff, 0.12))
ctx.setLineWidth(8)
ctx.strokePath()
ctx.restoreGState()

ctx.restoreGState() // end body clip

// MARK: - Export

let image = ctx.makeImage()!
let outPath = URL(fileURLWithPath: FileManager.default.currentDirectoryPath).appendingPathComponent("assets/icon.png")
try? FileManager.default.createDirectory(at: outPath.deletingLastPathComponent(), withIntermediateDirectories: true)
let dest = CGImageDestinationCreateWithURL(outPath as CFURL, UTType.png.identifier as CFString, 1, nil)!
CGImageDestinationAddImage(dest, image, nil)
guard CGImageDestinationFinalize(dest) else {
    fputs("Failed to write icon PNG\n", stderr)
    exit(1)
}
print("Wrote \(outPath.path)")
