import AppKit
import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing
import UniformTypeIdentifiers

@testable import PenguinMailModel
@testable import PenguinMailUI

/// A drag over a view, as AppKit hands it over.
@MainActor final class FakeDrag: NSObject, @preconcurrency NSDraggingInfo {
    let draggingPasteboard: NSPasteboard
    let draggingLocation: NSPoint
    weak var draggingDestinationWindow: NSWindow?
    init(_ board: NSPasteboard, at point: NSPoint, in window: NSWindow) {
        draggingPasteboard = board
        draggingLocation = point
        draggingDestinationWindow = window
    }
    var draggingSourceOperationMask: NSDragOperation { [.copy, .move, .generic] }
    var draggedImageLocation: NSPoint { draggingLocation }
    var draggedImage: NSImage? { nil }
    var draggingSource: Any? { nil }
    var draggingSequenceNumber: Int { 1 }
    var draggingFormation: NSDraggingFormation = .none
    var animatesToDestination = false
    var numberOfValidItemsForDrop = 1
    var springLoadingHighlight: NSSpringLoadingHighlight { .none }
    func slideDraggedImage(to screenPoint: NSPoint) {}
    func resetSpringLoading() {}
    func enumerateDraggingItems(
        options: NSDraggingItemEnumerationOptions, for view: NSView?, classes: [AnyClass],
        searchOptions: [NSPasteboard.ReadingOptionKey: Any],
        using block: (NSDraggingItem, Int, UnsafeMutablePointer<ObjCBool>) -> Void
    ) {}
}

/// Files dropped and pasted on the words of a message, and what the app
/// drags within itself.
@Suite(.serialized, .takesTurns) @MainActor
struct DropTests {
    func files() throws -> (text: URL, picture: URL) {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("drop-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let text = folder.appendingPathComponent("minutes.txt")
        try Data("minutes".utf8).write(to: text)
        let picture = folder.appendingPathComponent("dot.png")
        let image = try #require(
            NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: 4, pixelsHigh: 4, bitsPerSample: 8, samplesPerPixel: 4,
                hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
        try #require(image.representation(using: .png, properties: [:])).write(to: picture)
        return (text, picture)
    }

    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(20)
        while !done() {
            guard ContinuousClock.now < limit else {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    @Test func aFileDroppedOrPastedOnTheWordsIsAttachedAndLeavesNoPath() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { model.stop() }
        model.autosaveDelay = .seconds(600)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 700, height: 500), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentViewController = NSHostingController(rootView: ComposeView(model: model))
        window.layoutIfNeeded()
        try await until("the body") { model.body.view != nil }
        let view = try #require(model.body.view as? BodyTextView)
        model.body.insertText("Here they are")
        let (text, picture) = try files()
        let board = NSPasteboard(name: .init("drop-\(UUID().uuidString)"))
        defer { board.releaseGlobally() }
        board.writeObjects([text as NSURL, picture as NSURL])

        let drag = FakeDrag(board, at: view.convert(NSPoint(x: 5, y: 10), to: nil), in: window)
        #expect(view.draggingEntered(drag) == .copy)
        #expect(view.draggingUpdated(drag) == .copy)
        #expect(view.prepareForDragOperation(drag) && view.performDragOperation(drag))
        view.concludeDragOperation(drag)
        try await until("both files") { model.attachments.count == 2 }
        #expect(model.attachments.contains { $0.filename == "minutes.txt" && $0.contentId == nil })
        #expect(model.attachments.contains { $0.filename == "dot.png" && $0.contentId != nil })
        #expect(!model.body.string.contains("minutes"), "no path in the message: \(model.body.string)")
        #expect(BodyTextView.files(on: board).count == 2)

        view.clipboard = board
        view.paste(nil)
        try await until("the pasted files") { model.attachments.count == 4 }
        #expect(!model.body.string.contains("minutes"), "\(model.body.string)")

        model.setPreviewing(true, dark: false)
        try await until("the preview") { !view.isEditable }
        #expect(view.draggingEntered(drag) == [] && !view.performDragOperation(drag))
    }

    /// A view that takes drops, in a window, with one item let go over it.
    func letGo<T: Encodable>(_ item: T, on view: NSView, in window: NSWindow) throws -> Bool {
        let board = NSPasteboard(name: .init("drop-\(UUID().uuidString)"))
        defer { board.releaseGlobally() }
        let held = NSPasteboardItem()
        held.setData(try JSONEncoder().encode(item), forType: .init(UTType.json.identifier))
        board.writeObjects([held])
        let middle = view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
        let drag = FakeDrag(board, at: middle, in: window)
        guard view.draggingEntered(drag) != [], view.prepareForDragOperation(drag) else { return false }
        let took = view.performDragOperation(drag)
        view.concludeDragOperation(drag)
        return took
    }

    /// Every row of the sidebar has one place to drop on, which takes a
    /// conversation and a label alike.
    @Test func aConversationAndALabelBothLandOnASidebarRow() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        try await until("the list") { model.sidebar != nil && !model.rows.isEmpty }
        func labels() -> [SidebarRowData] {
            (model.sidebar?.accounts ?? []).flatMap(\.rows).filter { labelOf($0) != nil }
        }
        func labelOf(_ row: SidebarRowData) -> DraggedLabel? {
            guard case .label(let account, let id) = row.key else { return nil }
            return DraggedLabel(account: account, id: id)
        }
        // The demo's account has one label, and nesting takes two.
        let target = try #require(labels().first)
        let home = try #require(labelOf(target)).account
        let handle = try await mail.openOrganize(account: home)
        _ = try await handle?.create(name: "Dragged")
        model.organize.changed()
        try await until("the second label") { labels().contains { $0.title == "Dragged" } }
        let moved = try #require(labels().first { $0.title == "Dragged" }.flatMap(labelOf))
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentViewController = NSHostingController(
            rootView: SidebarRowView(model: model, row: target, base: 0)
                .frame(width: 300, height: 40))
        window.orderBack(nil)
        window.layoutIfNeeded()
        func takers(_ view: NSView) -> [NSView] {
            (view.registeredDraggedTypes.isEmpty ? [] : [view]) + view.subviews.flatMap(takers)
        }
        try await until("the row") { !takers(window.contentView!).isEmpty }
        let areas = takers(try #require(window.contentView))
        #expect(areas.count == 1, "two would lie over each other")

        #expect(try letGo(SidebarDrop.label(moved), on: areas[0], in: window))
        // Nested, it sits a step deeper.
        try await until("the label to nest") {
            labels().contains { $0.title.hasSuffix("Dragged") && $0.depth > target.depth }
        }

        model.dismissToast()
        let thread = try #require(model.rows.first { $0.key.account == home }).key
        #expect(try letGo(SidebarDrop.threads(DraggedThreads([thread])), on: areas[0], in: window))
        try await until("the message to move") { model.toast != nil }
        #expect(model.toastCanUndo, "it moved, and can come back: \(model.toast ?? "")")
    }
}
