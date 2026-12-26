import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The main window follows what a settings change leaves to redo. The
/// engine's own word of it is simulated here: a demo core with a deaf
/// listener hears none.
@Suite(.serialized, .takesTurns) @MainActor
struct EffectTests {
    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(60)
        while !done() {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    func opened() async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        return (model, mail)
    }

    @Test func turningPreviewLinesOffRedrawsTheRows() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let before = try #require(model.listLook).previewLines
        #expect(before > 0)
        let settings = try await mail.openSettings()
        _ = try await settings.setChoice(key: "preview-lines", index: 0)
        // The list still draws what it read.
        #expect(model.listLook?.previewLines == before)
        model.engineChanged(.settingsChanged(effects: [.rowAppearance]))
        try await until("the look") { model.listLook?.previewLines == 0 }
        _ = try await settings.setChoice(key: "preview-lines", index: UInt32(before))
    }

    @Test func aBiggerTextSizeZoomsThePage() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        await model.conversation.readTextSize()
        let before = model.conversation.zoom
        let settings = try await mail.openSettings()
        // Larger is the last of the four sizes.
        _ = try await settings.setChoice(key: "text-size", index: 3)
        model.engineChanged(.settingsChanged(effects: [.textSize]))
        try await until("the zoom") { model.conversation.zoom > before }
        _ = try await settings.setChoice(key: "text-size", index: 1)
    }

    @Test func oneAtATimeHidesTheList() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count > 1 }
        #expect(model.columns == .all)
        let settings = try await mail.openSettings()
        _ = try await settings.setChoice(key: "list-layout", index: 1)
        model.engineChanged(.settingsChanged(effects: [.mailLayout]))
        try await until("the layout") { model.listLook?.oneAtATime == true }
        #expect(model.columns == .list)
        model.select(thread: model.rows[0].key)
        #expect(model.columns == .reader)
        model.select(thread: nil)
        #expect(model.columns == .list)
        _ = try await settings.setChoice(key: "list-layout", index: 0)
    }

    @Test func everyEffectHasAHandler() {
        #expect(MainModel.everyEffect.count == 25)
        #expect(Set(MainModel.everyEffect).count == 25)
        for kind in MainModel.everyEffect {
            switch MainModel.handling(kind) {
            case .steps(let steps): #expect(!steps.isEmpty, "\(kind) redoes nothing")
            case .elsewhere(let why): #expect(!why.isEmpty, "\(kind) says nothing")
            }
        }
    }

    @Test func theCalendarEffectIsRustsToRedraw() {
        // The owner redraws the open calendar, its list and the next-event
        // card on a calendar setting; the window has nothing to add.
        guard case .elsewhere(let why) = MainModel.handling(.calendar) else {
            Issue.record("the calendar effect has steps here")
            return
        }
        #expect(why.contains("Rust redraws"))
    }

    @Test func aLanguageChangeSaysItShowsAfterARestart() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        var restarted = false
        model.restart = { restarted = true }
        model.engineChanged(.settingsChanged(effects: [.language]))
        #expect(model.toast == tr("Penguin Mail shows the new language after a restart"))
        let button = try #require(model.toastButton, "Restart sits beside the line")
        #expect(button.title == tr("Restart"))
        #expect(button.lasting, "nothing changes until the restart, so the toast stays")
        button.action()
        #expect(restarted)
    }
}
