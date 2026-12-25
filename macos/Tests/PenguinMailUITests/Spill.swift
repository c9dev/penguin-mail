import AppKit
import SwiftUI

/// How far what `view` draws goes past its edges, in points, when it is
/// given `size`: past the top, the leading edge, the bottom and the
/// trailing edge. A sheet cuts that off.
@MainActor func spill<V: View>(_ view: V, size: CGSize) -> NSEdgeInsets {
    let margin: CGFloat = 120
    let whole = CGRect(x: 0, y: 0, width: size.width + 2 * margin, height: size.height + 2 * margin)
    let host = NSHostingView(rootView: view.frame(width: size.width, height: size.height).padding(margin))
    let window = NSWindow(contentRect: whole, styleMask: [.borderless], backing: .buffered, defer: false)
    window.appearance = NSAppearance(named: .aqua)
    window.contentView = host
    host.frame = whole
    host.layoutSubtreeIfNeeded()
    host.displayIfNeeded()
    guard
        let bitmap = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int(whole.width), pixelsHigh: Int(whole.height),
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0), let data = bitmap.bitmapData
    else { return NSEdgeInsets() }
    host.cacheDisplay(in: host.bounds, to: bitmap)
    var (left, right, top, bottom) = (Int.max, Int.min, Int.max, Int.min)
    for y in 0..<bitmap.pixelsHigh {
        for x in 0..<bitmap.pixelsWide where data[y * bitmap.bytesPerRow + x * 4 + 3] > 40 {
            (left, right, top, bottom) = (min(left, x), max(right, x), min(top, y), max(bottom, y))
        }
    }
    guard left <= right else { return NSEdgeInsets() }
    return NSEdgeInsets(
        top: max(0, margin - CGFloat(top)), left: max(0, margin - CGFloat(left)),
        bottom: max(0, CGFloat(bottom + 1) - margin - size.height),
        right: max(0, CGFloat(right + 1) - margin - size.width))
}
