import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Opening a draft from Drafts, and a draft the server still holds.
@Suite(.serialized, .takesTurns) @MainActor
struct DraftsTests {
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

    @Test func returnOnADraftRowOpensItsComposer() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .drafts))
        // The inbox the window opened on can still be on screen.
        try await until("the draft rows") { model.rows.first?.subject == "Estimate check" }
        #expect(model.showsDrafts)
        var opened: [DraftData] = []
        model.compose = { opened.append($0) }
        let key = model.rows[0].key
        await model.editDraft(key)
        let draft = try #require(opened.first, "Rust's words: \(model.toast ?? "")")
        #expect(draft.subject == "Estimate check")
        #expect(draft.to.contains { $0.contains("priya@fernwood.example") })
        #expect(draft.locked == nil)
        model.select(mailbox: .unified(standard: .inbox))
        #expect(!model.showsDrafts)
    }

    @Test func aDraftThatWillNotOpenSaysWhy() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        var opened: [DraftData] = []
        model.compose = { opened.append($0) }
        await model.editDraft(model.rows[0].key)
        #expect(opened.isEmpty)
        #expect(model.toast?.contains("no draft") == true, "Rust's words: \(model.toast ?? "")")
    }

    @Test func aDraftOpenedAfterTheWindowClosedOpensNothing() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.drafter = { _ in
            for await _ in gate { break }
            return .opened(draft: try await mail.blank(account: nil))
        }
        var opened: [DraftData] = []
        var given: [DraftData] = []
        model.compose = { opened.append($0) }
        model.giveBack = { given.append($0) }
        let key = ThreadKey(account: 1, threadId: "t", messageId: nil)
        let editing = Task { await model.editDraft(key) }
        await Task.yield()
        model.stop()
        release.yield()
        await editing.value
        #expect(opened.isEmpty, "a closed window opens no composer")
        #expect(given.count == 1, "and a message Rust called back from the server is handed back")
    }

    func composer(locked: LockedData? = nil) async throws -> (PenguinMail, ComposeModel) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        var draft = try await mail.blank(account: nil)
        draft.locked = locked
        let model = ComposeModel(mail: mail, draft: draft)
        model.autosaveDelay = .seconds(600)
        return (mail, model)
    }

    @Test func aLockedDraftShowsItsBannerAndCannotSend() async throws {
        let notice = "The server still holds this message and sends it at its hour."
        let key = ThreadKey(account: 1, threadId: "t-held", messageId: "m")
        let (mail, model) = try await composer(locked: LockedData(notice: notice, cancel: key))
        defer { model.stop(); mail.close() }
        #expect(model.locked?.notice == notice)
        model.to.typing = "ann@example.org"
        model.to.commit()
        var sent = 0
        model.sender = { _, _, _ in
            sent += 1
            return .handed
        }
        await model.send()
        #expect(sent == 0, "nothing goes out from a locked message")
        // Cancel Send hands it back to Drafts and closes this window.
        var said: [String] = []
        model.told = { said.append($0) }
        var closed = false
        model.closeWindow = { closed = true }
        model.canceller = { keys in
            #expect(keys == [key])
            return CancelData(lines: ["Canceled"], reopen: [])
        }
        await model.cancelLockedSend()
        #expect(said == ["Canceled"])
        #expect(closed)
    }

    @Test func aLockedDraftWithNoWayToCancelOffersNone() async throws {
        let (mail, model) = try await composer(
            locked: LockedData(notice: "Held.", cancel: nil))
        defer { model.stop(); mail.close() }
        var asked = false
        model.canceller = { _ in
            asked = true
            return CancelData(lines: [], reopen: [])
        }
        await model.cancelLockedSend()
        #expect(!asked)
    }

    @Test func closingAnUntouchedReopenedDraftHoldsItAgain() async throws {
        // The window opens on the demo's own draft, as Rust gives it.
        let (main, mail) = try await opened()
        defer { main.stop(); mail.close() }
        main.select(mailbox: .unified(standard: .drafts))
        // The inbox the window opened on can still be on screen.
        try await until("the draft rows") { main.rows.first?.subject == "Estimate check" }
        var drafts: [DraftData] = []
        main.compose = { drafts.append($0) }
        await main.editDraft(main.rows[0].key)
        let draft = try #require(drafts.first, "Rust's words: \(main.toast ?? "")")
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop() }
        var closed = false
        model.closeWindow = { closed = true }
        await model.close()
        #expect(closed)
        // A draft the server never held has nothing to give back: no words.
        var said: [String] = []
        model.told = { said.append($0) }
        #expect(said.isEmpty)
    }

    @Test func editDraftPressedTwiceBringsTheFirstWindowForward() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .drafts))
        try await until("the draft rows") { model.rows.first?.subject == "Estimate check" }
        var opened: [DraftData] = []
        var shown: [UInt64] = []
        model.compose = { opened.append($0) }
        model.showComposer = { shown.append($0) }
        let key = model.rows[0].key
        await model.editDraft(key)
        await model.editDraft(key)
        #expect(opened.count == 1, "one window per draft")
        #expect(shown == opened.map(\.composer))
    }

    @Test func aMessageWhoseHourPassedSaysSoAndStopsPromisingIt() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        var draft = try await mail.blank(account: nil)
        draft.sendAt = Int64(Date.now.timeIntervalSince1970 * 1000) + 200
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop(); mail.close() }
        model.hourAsker = { "Its time has passed." }
        #expect(model.scheduledLine != nil)
        await model.start()
        try await until("the hour") { model.scheduledLine == nil }
        #expect(model.notice == "Its time has passed.")
        #expect(model.draftData().sendAt == nil)
    }

    @Test func aSaveThatLeavesSendLaterSaysSoAndStopsPromisingTheHour() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        var draft = try await mail.blank(account: nil)
        draft.sendAt = Int64.max / 2
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop(); mail.close() }
        model.saver = { _ in SavedDraftData(draftId: "d", unscheduled: "Saved as a draft.") }
        model.body.insertText("Words")
        await model.saveDraft()
        #expect(model.notice == "Saved as a draft.", "not the plain Draft saved")
        #expect(model.scheduledLine == nil)
    }
}
