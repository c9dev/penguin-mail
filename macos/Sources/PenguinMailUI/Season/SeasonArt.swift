import AppKit
import PenguinMailFFI
import SwiftUI

/// A holiday's scene ready to draw: Rust's layout, and a picture for each
/// cell of its sheet.
struct SeasonArt: @unchecked Sendable {
    let scene: SeasonScene
    let size: CGSize
    let pictures: [Image]

    /// What a scene is drawn for. A change of any of it draws it again.
    struct Want: Hashable {
        let holiday: HolidayKind
        let dark: Bool
        /// Device pixels to a unit of art.
        let scale: Double
        let still: Bool
    }

    /// Lays the scene out and draws its sheet, away from the main thread.
    static func make(_ want: Want) async -> SeasonArt? {
        await Task.detached(priority: .userInitiated) {
            guard
                let scene = seasonScene(
                    holiday: want.holiday, dark: want.dark, scale: want.scale, still: want.still)
            else { return nil }
            let sheet = scene.sheet()
            guard let drawn = bitmap(svg: sheet.svg, width: Int(sheet.width), height: Int(sheet.height))
            else { return nil }
            let pictures = sheet.cells.map { cell in
                drawn.cropping(to: CGRect(cell)).map { Image(decorative: $0, scale: 1) }
                    ?? Image(decorative: drawn, scale: 1)
            }
            return SeasonArt(
                scene: scene, size: CGSize(width: scene.width(), height: scene.height()),
                pictures: pictures)
        }.value
    }

    /// Draws one frame, fitted into `room` and centered.
    func draw(_ frame: SeasonFrame, in context: GraphicsContext, room: CGSize) {
        let fit = min(room.width / size.width, room.height / size.height)
        var context = context
        context.translateBy(
            x: (room.width - size.width * fit) / 2, y: (room.height - size.height * fit) / 2)
        context.scaleBy(x: fit, y: fit)
        if frame.opacity < 1 {
            context.opacity = frame.opacity
            context.drawLayer { layer in
                var at = 0
                run(frame.steps, from: &at, in: layer)
            }
        } else {
            var at = 0
            run(frame.steps, from: &at, in: context)
        }
    }

    /// Draws the steps from `at` to the close of the group they are in.
    private func run(_ steps: [SeasonStep], from at: inout Int, in context: GraphicsContext) {
        while at < steps.count {
            let step = steps[at]
            at += 1
            switch step {
            case .picture(let picture, let place, let matrix):
                var placed = context
                placed.concatenate(CGAffineTransform(matrix))
                placed.draw(pictures[Int(picture)], in: CGRect(place))
            case .open(let clip, let opacity):
                var group = context
                if let clip {
                    let ellipse = Path(ellipseIn: CGRect(clip.around))
                    group.clip(to: ellipse.applying(CGAffineTransform(clip.matrix)))
                }
                var next = at
                if opacity < 1 {
                    group.opacity *= opacity
                    group.drawLayer { run(steps, from: &next, in: $0) }
                } else {
                    run(steps, from: &next, in: group)
                }
                at = next
            case .close:
                return
            }
        }
    }
}

/// An SVG drawn by AppKit at a size in pixels.
func bitmap(svg: String, width: Int, height: Int) -> CGImage? {
    guard let picture = NSImage(data: Data(svg.utf8)),
        let context = CGContext(
            data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpace(name: CGColorSpace.sRGB)!,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return nil }
    NSGraphicsContext.saveGraphicsState()
    defer { NSGraphicsContext.restoreGraphicsState() }
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
    picture.draw(in: CGRect(x: 0, y: 0, width: width, height: height))
    return context.makeImage()
}

extension CGRect {
    init(_ rect: SeasonRect) {
        self.init(x: rect.x, y: rect.y, width: rect.width, height: rect.height)
    }
}

extension CGAffineTransform {
    init(_ m: SeasonMatrix) {
        self.init(a: m.a, b: m.b, c: m.c, d: m.d, tx: m.tx, ty: m.ty)
    }
}
