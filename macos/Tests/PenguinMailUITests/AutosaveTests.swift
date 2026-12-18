import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Autosave timing and the question a window asks on closing, with Rust's
/// words and times and the saves held by hand.
@Suite(.serialized, .takesTurns) @MainActor
struct AutosaveTests {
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

    func opened() async throws -> (PenguinMail, ComposeModel) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        return (mail, model)
    }

    @Test func anEditWaitsForRustsQuietTimeBeforeSaving() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        var saves = 0
        model.saver = { _ in
            saves += 1
            return "draft-1"
        }
        model.autosaveDelay = .milliseconds(30)
        model.body.insertText("Hello")
        #expect(model.autosaveWaiting == .seconds(5), "Rust's quiet time, not a guess of the Mac's")
        try await until("the autosave") { saves == 1 }
        #expect(model.savedDraftId == "draft-1")
    }

    @Test func aFailedSaveBacksOffAsRustSays() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        struct Refused: Error {}
        var attempts = 0
        model.saver = { _ in
            attempts += 1
            throw Refused()
        }
        model.autosaveDelay = .milliseconds(20)
        model.body.insertText("Hello")
        try await until("the first try") { attempts == 1 }
        try await until("the backoff") { model.autosaveWaiting == .seconds(60) }
        // The writer rests, the next try waits as long as a second failure asks.
        try await until("the second try") { attempts == 2 }
        try await until("the longer backoff") { model.autosaveWaiting == .seconds(120) }
    }

    @Test func aLockedOrBlankOrEncryptedMessageIsNeverAutosaved() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        var saves = 0
        model.saver = { _ in
            saves += 1
            return "d"
        }
        // Only the explicit looks below may save: the clock is out of the way.
        model.autosaveDelay = .seconds(600)
        // Nothing written is blank, so there is nothing to keep.
        await model.autosaveNow()
        #expect(saves == 0)
        model.body.insertText("Hello")
        model.autosaveOn = false
        await model.autosaveNow()
        #expect(saves == 0, "Autosave Drafts is off")
        model.autosaveOn = true
        await model.chooseSign(false)
        model.encrypt = true
        await model.autosaveNow()
        #expect(saves == 0, "an encrypted draft is never saved quietly")
    }

    @Test func closingUnsavedTextAsks() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        model.autosaveDelay = .seconds(600)
        model.body.insertText("Words nothing has saved")
        var closed = false
        model.closeWindow = { closed = true }
        await model.closeRequested()
        let asked = try #require(model.closeAsked)
        #expect(asked.title == "Save as Draft?")
        #expect(asked.detail.hasPrefix("The draft is kept in "))
        #expect(!closed, "the window stays while it asks")
        await model.answerClose(.cancel)
        #expect(model.closeAsked == nil && !closed && model.phase == .editing)
    }

    @Test func aMessageWithNothingInItClosesWithoutAsking() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        var closed = false
        model.closeWindow = { closed = true }
        await model.closeRequested()
        #expect(model.closeAsked == nil && closed)
    }

    @Test func discardDeletesTheDraftTheComposerMade() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        model.autosaveDelay = .seconds(600)
        model.body.insertText("Words")
        await model.save()
        #expect(model.savedDraftId != nil)
        model.body.insertText(" and more")
        var closed = false
        model.closeWindow = { closed = true }
        await model.closeRequested()
        #expect(model.closeAsked != nil)
        await model.answerClose(.discard)
        #expect(closed && model.phase == .closed)
        #expect(model.savedDraftId == nil, "the draft it made is gone")
    }

    @Test func saveDraftThenCloseClosesOnlyAfterItLanded() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        model.autosaveDelay = .seconds(600)
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.saver = { _ in
            for await _ in gate { break }
            return "draft-9"
        }
        model.body.insertText("Words")
        var closed = false
        model.closeWindow = { closed = true }
        await model.closeRequested()
        let closing = Task { await model.answerClose(.save) }
        try await until("the save to start") { model.phase == .closing }
        #expect(!closed, "nothing closes while the save is out")
        release.yield()
        await closing.value
        #expect(closed)
        #expect(model.savedDraftId == "draft-9")
    }

    @Test func aCloseAnswerAfterTheWindowWentIsDropped() async throws {
        let (mail, model) = try await opened()
        defer { mail.close() }
        model.autosaveDelay = .seconds(600)
        model.body.insertText("Words")
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.closeAsker = { _ in
            for await _ in gate { break }
            return CloseQuestionData(
                title: "Late", detail: "", save: "Save", discard: "Discard", cancel: "Cancel")
        }
        let asking = Task { await model.closeRequested() }
        await Task.yield()
        model.stop()
        release.yield()
        await asking.value
        #expect(model.closeAsked == nil, "a gone window asks nobody")
    }

    @Test func anAutosaveFinishingAfterCloseKeepsItsDraft() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        model.autosaveDelay = .seconds(600)
        let (gate, release) = AsyncStream<Void>.makeStream()
        var saves = 0
        model.saver = { _ in
            saves += 1
            for await _ in gate { break }
            return "draft-1"
        }
        model.body.insertText("Words")
        let autosaving = Task { await model.autosaveNow() }
        try await until("the autosave to start") { saves == 1 }
        var closed = false
        model.closeWindow = { closed = true }
        let closing = Task { await model.close() }
        await Task.yield()
        release.yield()
        await autosaving.value
        await closing.value
        #expect(saves == 1, "the close waited for the save instead of making a second draft")
        #expect(model.savedDraftId == "draft-1")
        #expect(closed)
    }

    @Test func savingByHandSaysWhereTheDraftIs() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        model.autosaveDelay = .seconds(600)
        model.body.insertText("Words")
        await model.saveDraft()
        #expect(model.notice == "Draft saved")
        #expect(model.keptLine?.hasPrefix("The draft is kept in ") == true)
    }
}
