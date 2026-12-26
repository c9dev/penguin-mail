import AppKit
import Observation
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The line at the foot of a window: how long it stays, and that VoiceOver
/// hears it.
@Suite(.serialized, .takesTurns) @MainActor
struct ToastTests {
    @Observable final class Said {
        var text: String? = "Archived"
        var turn = 1
        var gone = 0
    }

    struct Host: View {
        let said: Said
        var body: some View {
            ToastBar(
                text: said.text, turn: said.turn, canUndo: true, undo: {},
                dismiss: { said.gone += 1; said.text = nil }, stay: .milliseconds(600))
        }
    }

    @Test func theSameWordsAgainStartTheirTimeOverAndAreReadAgain() async throws {
        var heard: [String] = []
        let before = Spoken.post
        Spoken.post = { heard.append($0) }
        defer { Spoken.post = before }
        let said = Said()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 100), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentViewController = NSHostingController(rootView: Host(said: said))
        window.orderBack(nil)
        try await Task.sleep(for: .milliseconds(400))
        said.turn = 2
        try await Task.sleep(for: .milliseconds(400))
        #expect(said.text == "Archived", "the second line has its own full time")
        #expect(said.gone == 0)
        #expect(heard == ["Archived", "Archived"])
        let limit = ContinuousClock.now + .seconds(20)
        while said.text != nil, ContinuousClock.now < limit { try await Task.sleep(for: .milliseconds(10)) }
        #expect(said.gone == 1, "and goes once")
    }

    /// Observation leaves out a change to an equal value, and the count must
    /// not.
    @Test func aModelCountsTheSameLineTwice() throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = MainModel(mail: mail)
        defer { model.stop() }
        let before = model.toastTurn
        model.say("Archived")
        model.say("Archived")
        #expect(model.toastTurn == before + 2)
    }
}
