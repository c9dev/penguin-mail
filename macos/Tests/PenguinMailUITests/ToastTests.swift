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
        var wentAt: ContinuousClock.Instant?
    }

    struct Host: View {
        static let stay: Duration = .seconds(3)
        let said: Said
        var body: some View {
            ToastBar(
                text: said.text, turn: said.turn, canUndo: true, undo: {},
                dismiss: { said.gone += 1; said.text = nil; said.wentAt = .now }, stay: Self.stay)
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
        let limit = ContinuousClock.now + .seconds(60)
        while heard.isEmpty, ContinuousClock.now < limit { try await Task.sleep(for: .milliseconds(10)) }
        try await Task.sleep(for: .seconds(1))
        // Measured from here, so a slow machine makes the line stay longer, not shorter.
        let again = ContinuousClock.now
        said.turn = 2
        while said.text != nil, ContinuousClock.now < limit { try await Task.sleep(for: .milliseconds(10)) }
        let wentAt = try #require(said.wentAt)
        #expect(wentAt - again >= Host.stay, "the second line has its own full time")
        #expect(heard == ["Archived", "Archived"])
        #expect(said.gone == 1, "and goes once")
    }

    /// The lines under Contacts and Tasks, the same words twice among them.
    @Test func theUndoLinesOfContactsAndTasksAreReadOut() async throws {
        var heard: [String] = []
        let before = Spoken.post
        Spoken.post = { heard.append($0) }
        defer { Spoken.post = before }
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let contacts = ContactsModel(mail: mail)
        let tasks = TasksModel(mail: mail)
        await contacts.open()
        await tasks.open()
        defer { contacts.close(); tasks.close(); mail.close() }
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 200), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentViewController = NSHostingController(
            rootView: VStack { UndoLane(model: contacts); TasksLane(tasks: tasks) }.frame(width: 400, height: 200))
        window.orderBack(nil)
        func hears(_ lines: [String]) async throws {
            let limit = ContinuousClock.now + .seconds(20)
            while heard != lines, ContinuousClock.now < limit { try await Task.sleep(for: .milliseconds(10)) }
            #expect(heard == lines)
        }
        contacts.heard(lane: ContactLaneData(words: "Deleted Rui", undo: true, token: 901, seconds: 60))
        try await hears(["Deleted Rui"])
        contacts.heard(lane: ContactLaneData(words: "Deleted Rui", undo: true, token: 902, seconds: 60))
        try await hears(["Deleted Rui", "Deleted Rui"])
        tasks.heard(lane: TasksLaneData(words: "Task done", undo: true, token: 903, seconds: 60))
        try await hears(["Deleted Rui", "Deleted Rui", "Task done"])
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
