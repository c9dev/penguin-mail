import AppKit
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// What the main window hosts while the calendar shows: the question a
/// change asks, the toast and the permission alert hang off the window, not
/// off the mail columns.
@Suite(.serialized, .takesTurns) @MainActor
struct CalendarHostTests {
    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(30)
        while !done() {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    func hosted(_ model: MainModel) -> NSWindow {
        let host = NSHostingView(rootView: MainView(model: model).frame(width: 1100, height: 700))
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 1100, height: 700), styleMask: [.titled, .resizable],
            backing: .buffered, defer: false)
        window.contentView = host
        window.makeKeyAndOrderFront(nil)
        return window
    }

    @Test func aChangesQuestionShowsOverTheCalendar() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        let window = hosted(model)
        defer { window.orderOut(nil); window.contentView = nil; model.stop(); mail.close() }
        await model.start()
        await model.spaces.show(.calendar)
        try await until("the calendar") { model.spaces.shown == .calendar }
        model.eventChanges.heard(
            question: EventQuestionData(
                token: 1, heading: "Move this event?", body: "The guests hear of it.",
                responses: [], defaultResponse: "", closeResponse: "", scopes: [], sendCheck: nil))
        try await until("the question's sheet") { window.attachedSheet != nil }
        await model.eventChanges.cancelQuestion()
        await model.spaces.show(.mail)
    }
}
