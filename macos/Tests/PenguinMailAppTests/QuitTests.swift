import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailApp
@testable import PenguinMailModel
@testable import PenguinMailUI

/// Quitting with work in flight: composers with words in them, and a
/// message waiting out its Undo delay.
@Suite(.serialized, .takesTurns) @MainActor
struct QuitTests {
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

    @Test func aComposerThatCannotSaveKeepsTheAppOpen() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        let lost = ComposeModel(mail: core.mail, draft: try await core.mail.blank(account: nil))
        lost.autosaveDelay = .seconds(600)
        // The core forgets the composer, so a save has nowhere to go.
        try await core.mail.closeComposer(draft: lost.draftData())
        lost.subject = "Cannot be kept"
        var revealed = false
        var closed = false
        lost.closeWindow = { closed = true }
        core.composers.add(lost, reveal: { revealed = true })
        #expect(await core.composers.saveAll(patience: .seconds(30)) == false)
        #expect(revealed, "the composer that could not save comes forward")
        #expect(!closed, "and its window stays")
        #expect(await core.prepareToQuit() == false, "so the app stays open")
    }

    /// Review Focus 1: a window that asked what to do on closing is still a
    /// composer with words in it, and quitting keeps them.
    @Test func quitSavesAComposerWithAPendingQuestion() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        let asking = ComposeModel(mail: core.mail, draft: try await core.mail.blank(account: nil))
        asking.autosaveDelay = .seconds(600)
        asking.subject = "Asked about, then quit"
        await asking.closeRequested()
        #expect(asking.closeAsked != nil, "the window is asking")
        var closed = false
        asking.closeWindow = { closed = true }
        core.composers.add(asking, reveal: {})
        #expect(await core.composers.saveAll(patience: .seconds(30)))
        #expect(closed)
        #expect(asking.savedDraftId != nil, "the words were kept")
    }

    @Test func aComposerThatSavedClosesItsWindow() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        let written = ComposeModel(mail: core.mail, draft: try await core.mail.blank(account: nil))
        written.autosaveDelay = .seconds(600)
        written.subject = "Kept at quit"
        var closed = false
        written.closeWindow = { closed = true }
        core.composers.add(written, reveal: {})
        #expect(await core.composers.saveAll(patience: .seconds(30)))
        #expect(closed)
        #expect(written.savedDraftId != nil)
    }

    @Test func quitSavesTheOpenTasksText() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        let tasks = core.main.tasks
        await tasks.open()
        try await until("the tasks") { tasks.page?.rows.isEmpty == false }
        tasks.pause = .seconds(600)
        let id = try #require(tasks.page?.rows.first?.id)
        tasks.open(id)
        try await until("the pane") { tasks.page?.open?.id == id }
        tasks.notes = "Typed, then quit"
        #expect(await core.prepareToQuit())
        let after = TasksModel(mail: core.mail)
        defer { after.close() }
        await after.open()
        after.open(id)
        try await until("the pane again") { after.page?.open?.id == id }
        #expect(after.notes == "Typed, then quit")
    }

    @Test func windowsThatNeverAnswerHoldTheQuitOnlyAsLongAsThePatience() async {
        let slow = await Composers.race(patience: .milliseconds(50)) {
            try? await Task.sleep(for: .seconds(30))
            return true
        }
        #expect(slow == nil)
        let quick = await Composers.race(patience: .seconds(30)) { false }
        #expect(quick == false)
    }

    @Test func theQuitLetsGoOfWorkThatCannotBeCanceled() async {
        // A call into Rust cannot be canceled: the patience has to end the
        // wait on it, not wait for it too.
        let started = ContinuousClock.now
        let slow = await Composers.race(patience: .milliseconds(50)) {
            await withCheckedContinuation { done in
                DispatchQueue.global().asyncAfter(deadline: .now() + 3) { done.resume(returning: true) }
            }
        }
        #expect(slow == nil)
        #expect(ContinuousClock.now - started < .seconds(1))
    }

    @Test func aComposerStillSendingGivesUpWhenTheQuitStopsWaiting() async {
        let task = Task { @MainActor in
            await ComposeModel.wait(while: { true })
        }
        try? await Task.sleep(for: .milliseconds(50))
        task.cancel()
        let finished = await Self.within(.seconds(2)) { await task.value }
        #expect(finished == false, "a canceled wait ended, and said it did not finish")
    }

    /// `work`'s answer, or nil when it takes longer than `limit`.
    static func within<T: Sendable>(_ limit: Duration, _ work: @escaping @Sendable () async -> T) async -> T? {
        await withTaskGroup(of: T?.self) { group in
            group.addTask { await work() }
            group.addTask { try? await Task.sleep(for: limit); return nil }
            let first = await group.next() ?? nil
            group.cancelAll()
            return first
        }
    }

    @Test func quittingWithNothingOpenIsReady() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        #expect(await core.prepareToQuit())
    }

    @Test func aMessageHeldForUndoGoesAtQuit() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        var draft = try await core.mail.blank(account: nil)
        draft.to = ["ann@example.com"]
        draft.subject = "Before I go"
        _ = try await core.mail.send(draft: draft, when: .now, answer: nil)
        try await until("the Undo offer") { core.sending.waiting != nil }
        #expect(await core.prepareToQuit())
        try await until("the line after the send") { core.sending.notice != nil }
    }
    /// Review Focus 1: a delete whose Undo is still up goes out before the
    /// app quits.
    @Test func quitSendsAHeldCalendarChange() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        await core.main.start()
        await core.main.calendar.open()
        try await until("the week") { core.main.calendar.page?.timed.isEmpty == false }
        let block = try #require(core.main.calendar.page?.timed.first { $0.block.title == "Dentist" })
        // Until the calendar list arrives Rust takes every calendar for a
        // read-only one, so the popover has no Delete and a delete is
        // left unanswered. Wait for the Delete.
        for _ in 0..<1200 {
            if await core.main.calendar.details(block.block.spot)?.delete != nil { break }
            try await Task.sleep(for: .milliseconds(5))
        }
        #expect(await core.main.calendar.delete(block.block.spot) == .done)
        try await until("the offer") { core.main.eventChanges.offer != nil }
        #expect(await core.prepareToQuit())
        try await until("the offer to end") { core.main.eventChanges.offer == nil }
    }

    @Test func quittingEndsTheChatWithoutAQuestion() async throws {
        let core = try AppCore.open(demo: true)
        await core.main.assistant.start()
        core.main.assistant.apply(.running(running: true))
        #expect(await core.prepareToQuit(), "a running turn does not hold the quit or ask anything")
        core.close()
        #expect(core.main.assistant.closed)
        core.main.assistant.sink.changed(change: .added(item: .you(text: "late")))
        try await Task.sleep(for: .milliseconds(80))
        #expect(core.main.assistant.entries.isEmpty, "nothing draws after the quit")
    }
}
