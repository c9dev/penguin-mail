import AppKit
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Draws the holiday look off screen, to look at. With
/// `PENGUIN_RENDER_DIR` set the pictures land there.
@Suite(.serialized, .takesTurns) @MainActor
struct SeasonRenderTests {
    /// Draws `view` once its art had time to load, and counts how many of
    /// its colors are far from gray: a page with no scene has next to none.
    @discardableResult
    func render<V: View>(_ view: V, named name: String, dark: Bool = false, size: CGSize) async throws -> Int {
        let host = NSHostingView(
            rootView: view.frame(width: size.width, height: size.height)
                .background(Color(nsColor: .windowBackgroundColor)))
        let window = NSWindow(
            contentRect: CGRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered,
            defer: false)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        window.contentView = host
        host.frame = CGRect(origin: .zero, size: size)
        var colored = 0
        let limit = ContinuousClock.now + .seconds(20)
        while true {
            host.layoutSubtreeIfNeeded()
            host.displayIfNeeded()
            try await Task.sleep(for: .milliseconds(200))
            let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: bitmap)
            let now = Self.colored(bitmap)
            // The same picture twice, with a scene in it, is the last one.
            if (now > 100 && now == colored) || ContinuousClock.now > limit {
                if let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] {
                    let png = try #require(bitmap.representation(using: .png, properties: [:]))
                    try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(name).png"))
                }
                return now
            }
            colored = now
        }
    }

    static func colored(_ bitmap: NSBitmapImageRep) -> Int {
        var count = 0
        for y in stride(from: 0, to: bitmap.pixelsHigh, by: 4) {
            for x in stride(from: 0, to: bitmap.pixelsWide, by: 4) {
                guard let c = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                let parts = [c.redComponent, c.greenComponent, c.blueComponent]
                if c.alphaComponent > 0.5, parts.max()! - parts.min()! > 0.2 { count += 1 }
            }
        }
        return count
    }

    func opened(on day: String) async throws -> (MainModel, PenguinMail) {
        pretendToday(day)
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        // Still art, so two pictures of it are the same.
        model.season.lessMotion = { true }
        await model.start()
        await model.season.refresh()
        await model.next.refresh()
        return (model, mail)
    }

    @Test func theSidebarAndTheEmptyPanesDraw() async throws {
        let days = ["2026-12-24", "2026-10-31", "2027-03-28", "2026-12-31", "2027-02-06", "2027-02-14"]
        for day in days {
            let (model, mail) = try await opened(on: day)
            defer { model.stop(); mail.close() }
            let dress = try #require(model.season.dress)
            for dark in [false, true] where day == days[0] || !dark {
                let tail = "\(day)\(dark ? "-dark" : "")"
                let page = try await render(
                    SeasonPage(dress: dress, words: dress.reading), named: "season-reading-\(tail)",
                    dark: dark, size: CGSize(width: 520, height: 420))
                #expect(page > 100, "\(day): the scene draws: \(page)")
            }
            guard day == days[0] else { continue }
            try await render(
                SeasonPage(dress: dress, words: dress.zero, title: .title3.weight(.heavy)),
                named: "season-zero", size: CGSize(width: 340, height: 420))
            for dark in [false, true] {
                try await render(
                    VStack(spacing: 0) { SidebarList(model: model); SidebarFoot(model: model, penguin: true) }
                        .modifier(SeasonColor(accent: dress.accent)),
                    named: "season-sidebar\(dark ? "-dark" : "")", dark: dark,
                    size: CGSize(width: 260, height: 700))
            }
            try await render(
                ThreadList(model: model).modifier(SeasonColor(accent: dress.accent)),
                named: "season-list", size: CGSize(width: 360, height: 500))
            let about = AboutModel(mail: mail)
            await about.load()
            #expect(about.about?.season == .christmas)
            try await render(AboutView(model: about), named: "season-about", size: CGSize(width: 380, height: 620))
        }
    }

    @Test func aSceneMovesFromFrameToFrameWithItsConfetti() async throws {
        let want = SeasonArt.Want(holiday: .christmas, dark: false, scale: 1, still: false)
        let art = try #require(await SeasonArt.make(want))
        var seen: [Data] = []
        for (seconds, burst) in [(0.05, nil), (0.5, 0.3), (1.0, 0.8), (3.0, nil), (9.0, nil), (30.0, nil)] as [(Double, Double?)] {
            let frame = art.scene.frame(seconds: seconds, burst: burst)
            let renderer = ImageRenderer(
                content: Canvas { art.draw(frame, in: $0, room: $1) }.frame(width: 520, height: 300))
            let picture = try #require(renderer.cgImage)
            let bitmap = NSBitmapImageRep(cgImage: picture)
            let png = try #require(bitmap.representation(using: .png, properties: [:]))
            if let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] {
                try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent("season-frame-\(seconds).png"))
            }
            seen.append(png)
        }
        #expect(Set(seen.prefix(5)).count == 5, "each moment is a picture of its own")
        #expect(seen[4] == seen[5], "once settled, the last frame stays")
    }

    @Test func theSettingsGroupDrawsATileForEachHoliday() async throws {
        pretendToday("2026-12-24")
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = try #require(await SettingsModel.open(mail: mail))
        defer { model.close(); mail.close() }
        await model.load(.appearance)
        #expect(model.holidays?.tiles.count == 6)
        await model.set("seasonal-holiday.halloween", on: false, in: .appearance)
        #expect(model.holidays?.tiles.last?.on == false)
        let drawn = try await render(
            AppearancePane(model: model), named: "season-settings", size: CGSize(width: 620, height: 1300))
        #expect(drawn > 100, "the tiles draw: \(drawn)")
    }
}
