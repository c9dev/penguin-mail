import AppKit
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailUI

/// Escape in a sheet that holds typing.
@Suite(.serialized, .takesTurns) @MainActor
struct DiscardGuardTests {
    /// Presses Escape in a window with the sheet's Cancel, and says whether
    /// the sheet closed and whether a question came up.
    func escape(changed: Bool) async throws -> (closed: Bool, asked: Bool) {
        var closed = false
        let view = VStack {
            Text(verbatim: "words")
            DiscardingCancel(changed: changed) { closed = true }
        }
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: view.frame(width: 300, height: 200))
        window.makeKeyAndOrderFront(nil)
        defer { window.orderOut(nil); window.contentView = nil }
        let key = try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: "\u{1b}",
                charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53))
        // A busy machine takes a while to put the button up, and until then
        // nothing takes the key.
        var taken = false
        for _ in 0..<1000 where !closed && window.attachedSheet == nil {
            if !taken { taken = window.performKeyEquivalent(with: key) }
            try await Task.sleep(for: .milliseconds(10))
        }
        return (closed, window.attachedSheet != nil)
    }

    @Test func escapeAsksOnlyWhenSomethingWouldBeLost() async throws {
        let clean = try await escape(changed: false)
        #expect(clean.closed && !clean.asked)
        let typed = try await escape(changed: true)
        #expect(!typed.closed && typed.asked, "Discard Changes? comes first")
    }
}
