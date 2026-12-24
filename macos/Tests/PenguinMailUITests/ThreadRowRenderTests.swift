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
        // Two pixels to a point whatever the screen has: a plain screen, as
        // on CI, would give a quarter of the ink a Retina one does.
        let bitmap = try #require(
            NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: Int(size.width) * 2, pixelsHigh: Int(size.height) * 2,
                bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
        bitmap.size = size
        host.cacheDisplay(in: host.bounds, to: bitmap)
        // Pixels that are not the page's white: a blank picture has none.
        var inked = 0
        for y in stride(from: 0, to: bitmap.pixelsHigh, by: 3) {
            for x in stride(from: 0, to: bitmap.pixelsWide, by: 3) {
                if let c = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB),
                    c.redComponent < 0.95 || c.greenComponent < 0.95 || c.blueComponent < 0.95
                {
                    inked += 1
                }
            }
        }
        if let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] {
            let png = try #require(bitmap.representation(using: .png, properties: [:]))
            try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(name).png"))
        }
        return inked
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
            #expect(colors > 200, "the list draws more than a blank page: \(colors) inked pixels")
        }
    }

    @Test func aRowTheServerHoldsCarriesItsChip() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        let limit = ContinuousClock.now + .seconds(60)
        while model.rows.isEmpty {
            if ContinuousClock.now > limit { Issue.record("no rows"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        var held = model.rows[0]
        held.held = true
        held.scheduled = true
        held.snippet = "Sends Mon 19 Oct at 08:30"
        held.note = "The server sends it."
        held.snippetLines = 2
        let plain = try render(
            ThreadRowView(row: model.rows[0], look: model.listLook, faces: model.faces, showsFace: false),
            named: "row-plain", dark: false, size: CGSize(width: 420, height: 90))
        let chip = try render(
            ThreadRowView(row: held, look: model.listLook, faces: model.faces, showsFace: false),
            named: "row-held", dark: false, size: CGSize(width: 420, height: 90))
        #expect(chip > 0 && plain > 0)
    }

    @Test func aRowUnderThePointerShowsItsButtonsInTheDatesPlace() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        let limit = ContinuousClock.now + .seconds(60)
        while model.rows.isEmpty {
            if ContinuousClock.now > limit { Issue.record("no rows"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        let row = model.rows[0]
        #expect(row.buttons.trash && row.buttons.flag, "an inbox row offers both")
        var waiting = row
        waiting.buttons = RowButtonsData(trash: false, flag: false)
        for (name, shown, pointed) in [
            ("row-buttons", row, true), ("row-buttons-dark", row, true), ("row-none", waiting, true),
        ] {
            let drawn = try render(
                ThreadRowView(
                    row: shown, look: model.listLook, faces: model.faces, showsFace: false, pointed: pointed),
                named: name, dark: name.hasSuffix("dark"), size: CGSize(width: 420, height: 90))
            #expect(drawn > 0)
        }
    }

    @Test func theManySelectedPageAndTheEmptyListDraw() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        let limit = ContinuousClock.now + .seconds(60)
        while model.rows.count < 3 {
            if ContinuousClock.now > limit { Issue.record("no rows"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        model.select(many: Set(model.rows.prefix(3).map(\.key)))
        while model.selectionFacts == nil {
            if ContinuousClock.now > limit { Issue.record("no facts"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        let many = try render(
            ManySelected(model: model), named: "many-selected", dark: false, size: CGSize(width: 500, height: 360))
        #expect(many > 100, "the page draws more than a blank one: \(many) inked pixels")
        model.searchText = "zzzzqqqqxxxx"
        model.submitSearch()
        while !(model.rows.isEmpty && model.header?.empty.title.isEmpty == false && model.listState == .loaded) {
            if ContinuousClock.now > limit { Issue.record("no empty list"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        let empty = try render(
            ThreadList(model: model), named: "list-empty", dark: false, size: CGSize(width: 420, height: 420))
        #expect(empty > 100, "the empty list draws its state: \(empty) inked pixels")
    }

    @Test func theRemindSheetDrawsRustsTimes() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { mail.close() }
        let ask = MainModel.RemindAsk(key: nil)
        let drawn = try render(
            RemindSheet(model: model, ask: ask), named: "remind-sheet", dark: false,
            size: CGSize(width: 320, height: 300))
        #expect(drawn > 300, "the sheet draws its choices: \(drawn) inked pixels")
    }
}
