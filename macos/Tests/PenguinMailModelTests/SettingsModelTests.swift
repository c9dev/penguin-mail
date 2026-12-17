import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// The Settings window's model on a demo core: Rust builds every row, and
/// this holds them. Demo cores share the demo's folders, so these take
/// turns.
@Suite(.serialized, .takesTurns) @MainActor
struct SettingsModelTests {
    func opened() async throws -> (SettingsModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = try #require(await SettingsModel.open(mail: mail))
        return (model, mail)
    }

    func row(_ groups: [PaneGroup], _ wanted: String) -> PaneRow? {
        groups.flatMap(\.rows).first {
            switch $0 {
            case .switch(let key, _, _, _, _), .choice(let key, _, _, _, _, _): key == wanted
            }
        }
    }

    @Test func aSwitchSavesAndReadsBack() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.reading)
        guard case .switch(_, _, _, let before, _)? = row(model.reading, "threading") else {
            Issue.record("no Threading switch")
            return
        }
        await model.set("threading", on: !before, in: .reading)
        guard case .switch(_, _, _, let after, _)? = row(model.reading, "threading") else {
            Issue.record("the row went away")
            return
        }
        #expect(after == !before)
    }

    @Test func aRowRustTurnsOffIsDisabled() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.reading)
        // No model is chosen for the assistant in the demo.
        guard case .switch(_, _, _, _, let enabled)? = row(model.reading, "read-bookings-with-assistant")
        else {
            Issue.record("no Read Bookings switch")
            return
        }
        #expect(!enabled)
    }

    @Test func forgettingAnImageSenderLeavesTheListAsRustHasIt() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.reading)
        let before = try #require(model.imageSenders)
        #expect(before.rows.isEmpty, "the demo allows no sender")
        await model.forgetImageSender("someone@example.com")
        let after = try #require(model.imageSenders)
        #expect(after.rows.isEmpty)
        #expect(after.summary == before.summary)
    }

    @Test func theStyleIsTheCoresToAskFor() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.appearance)
        guard case .choice(_, _, _, let labels, _, _)? = row(model.appearance, "style") else {
            Issue.record("no Style choice")
            return
        }
        #expect(labels.count == 3)
        await model.choose("style", 2, in: .appearance)
        #expect(try await mail.appearance().scheme == .dark)
        await model.choose("style", 0, in: .appearance)
        #expect(try await mail.appearance().scheme == .system)
    }

    /// Review Focus 3: the window closes before the core answers.
    @Test func aClosedSettingsWindowDropsTheReadingAnswer() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        let loading = Task { await model.load(.reading) }
        model.close()
        await loading.value
        try await Task.sleep(for: .milliseconds(300))
        #expect(model.reading.isEmpty, "the answer reached a window that is gone")
        #expect(model.imageSenders == nil)
        // The core is still there for the next window.
        #expect(!(try await mail.accounts()).isEmpty)
    }

    @Test func neverTranslateListsLanguagesAndKeepsAChoice() async throws {
        let (model, mail) = try await opened()
        defer { model.close(); mail.close() }
        await model.load(.appearance)
        let first = try #require(model.neverTranslate.first)
        await model.setNeverTranslate(first.code, !first.never)
        #expect(model.neverTranslate.first { $0.code == first.code }?.never == !first.never)
    }
}
