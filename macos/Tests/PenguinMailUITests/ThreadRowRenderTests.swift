import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailUI

/// Draws the demo's inbox off screen, to look at. With `PENGUIN_RENDER_DIR`
/// set the pictures land there.
@Suite(.serialized, .takesTurns) @MainActor
struct ThreadRowRenderTests {
    func render<V: View>(_ view: V, named name: String, dark: Bool, size: CGSize) throws -> Int {
        let host = NSHostingView(rootView: view.frame(width: size.width, height: size.height))
        let window = NSWindow(
            contentRect: CGRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered,
            defer: false)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        window.contentView = host
        host.frame = CGRect(origin: .zero, size: size)
        host.layoutSubtreeIfNeeded()
        host.displayIfNeeded()
        let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        // Distinct colors drawn: a blank or one-color picture is a failure.
        var seen = Set<UInt32>()
        for y in stride(from: 0, to: bitmap.pixelsHigh, by: 3) {
            for x in stride(from: 0, to: bitmap.pixelsWide, by: 3) {
                if let c = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) {
                    seen.insert(
                        UInt32(c.redComponent * 255) << 16 | UInt32(c.greenComponent * 255) << 8
                            | UInt32(c.blueComponent * 255))
                }
            }
        }
        if let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] {
            let png = try #require(bitmap.representation(using: .png, properties: [:]))
            try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(name).png"))
        }
        return seen.count
    }

    @Test func theDemoListRendersWithAvatarsAndMarks() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        let limit = ContinuousClock.now + .seconds(60)
        while model.rows.isEmpty || model.listLook == nil {
            if ContinuousClock.now > limit { Issue.record("no rows"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        for row in model.rows.prefix(8) {
            if let avatar = row.avatar { await model.faces.load(avatar) }
        }
        for (name, dark) in [("list-light", false), ("list-dark", true)] {
            let colors = try render(
                ThreadList(model: model), named: name, dark: dark, size: CGSize(width: 420, height: 640))
            #expect(colors > 6, "the list draws more than a blank page: \(colors) colors")
        }
    }
}
