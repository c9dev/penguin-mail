import AppKit
import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// A window whose fields have the cursor as they do in the one in front, while
/// the person's own app stays in front.
final class FrontWindow: NSWindow {
    override var isKeyWindow: Bool { true }
    override var isMainWindow: Bool { true }
}

/// When the message takes changes, and that no word typed at a bad moment is
/// lost: while it is sent, while the server holds it, under the preview, and
/// while Rust makes the body over.
@Suite(.serialized, .takesTurns) @MainActor
struct ComposeGuardTests {
    func demo() throws -> PenguinMail { try PenguinMail.openOnOwnThread(demo: true, listener: Deaf()) }

    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(30)
        while !done() {
            guard ContinuousClock.now < limit else {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    /// The composer in a window, and the body's text view in it.
    func shown(_ model: ComposeModel) async throws -> (NSWindow, BodyTextView) {
        let window = FrontWindow(
            contentRect: NSRect(x: 0, y: 0, width: 700, height: 500), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: ComposeView(model: model))
        window.layoutIfNeeded()
        try await until("the body") { model.body.view != nil }
        return (window, try #require(model.body.view as? BodyTextView))
    }

    /// What a key press does: the view asks before it takes the character.
    func type(_ text: String, into view: BodyTextView) {
        view.insertText(text, replacementRange: view.selectedRange())
    }

    @Test func theBodyTakesNoKeysWhileTheMessageIsSent() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { model.stop() }
        model.autosaveDelay = .seconds(600)
        model.to.typing = "ada@example.com"; model.to.commit()
        model.subject = "Lunch"
        model.body.insertText("At noon.")
        let (window, view) = try await shown(model)
        defer { window.close() }
        type(" Yes.", into: view)
        #expect(model.body.string.contains("Yes."))

        let (gate, release) = AsyncStream<Void>.makeStream()
        model.sender = { _, _, _ in
            for await _ in gate { break }
            return .refused(problems: ["Not now"])
        }
        let sending = Task { await model.send() }
        try await until("the send") { model.phase == .sending && !view.isEditable }
        let before = model.body.string
        type("lost?", into: view)
        model.toggle(.bold)
        await model.attach([URL(fileURLWithPath: "/etc/hosts")])
        #expect(model.body.string == before, "what went out is what is on screen")
        #expect(model.attachments.isEmpty)
        release.yield()
        await sending.value
        try await until("the keys again") { view.isEditable }
        type(" More.", into: view)
        #expect(model.body.string.contains("More."), "a refused message takes words again")
    }

    @Test func aMessageTheServerHoldsTakesNothingAndQuitsQuietly() async throws {
        let mail = try demo()
        defer { mail.close() }
        var draft = try await mail.blank(account: nil)
        draft.subject = "Held"
        draft.html = "<p>Held words</p>"
        draft.locked = LockedData(notice: "Held by the server", cancel: nil)
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop() }
        let (window, view) = try await shown(model)
        defer { window.close() }
        #expect(!view.isEditable && view.isSelectable, "the words can still be copied")
        type("lost?", into: view)
        model.toggle(.bold)
        model.toggle(list: .bullets)
        await model.attach([URL(fileURLWithPath: "/etc/hosts")])
        await model.switchFormat(to: .markdown)
        #expect(model.editCount == 0)
        #expect(model.attachments.isEmpty && model.format == .rich)
        #expect(await model.flush(), "and quitting is not refused")
        #expect(model.savedDraftId == nil)
    }

    @Test func thePreviewTakesNoKeysButAPickedPictureGoesIn() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { model.stop() }
        model.autosaveDelay = .seconds(600)
        let (window, view) = try await shown(model)
        defer { window.close() }
        model.setPreviewing(true, dark: false)
        try await until("the preview") { !view.isEditable }
        type("unseen", into: view)
        #expect(!model.body.string.contains("unseen"))
        model.body.insertText("a template")
        #expect(model.body.string.contains("a template"), "what the model puts in goes in")
        #expect(!view.isEditable)
    }

    /// A message called back from the server, not touched, goes back to it on
    /// quitting as it does on closing.
    @Test func quittingHandsAnUntouchedHeldMessageBack() async throws {
        let mail = try demo()
        defer { mail.close() }
        var draft = try await mail.blank(account: nil)
        draft.subject = "For Monday"
        draft.draftId = "called-back"
        for touched in [false, true] {
            let model = ComposeModel(mail: mail, draft: draft)
            defer { model.stop() }
            model.autosaveDelay = .seconds(600)
            model.saver = { _ in throw CancellationError() }
            var held = 0
            model.holder = { _ in held += 1; return nil }
            if touched { model.subject = "For Tuesday" }
            #expect(await model.flush() == !touched)
            #expect(held == (touched ? 0 : 1))
        }
    }

    /// Closing takes the cursor out of the To field, which then turns what
    /// was typed into a chip. When that falls into the middle of the save,
    /// the save must not look as if it had missed something.
    @Test func anAddressCommittedDuringTheSaveRefusesNoQuit() async throws {
        let mail = try demo()
        defer { mail.close() }
        for closing in [false, true] {
            let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
            defer { model.stop() }
            model.autosaveDelay = .seconds(600)
            var closed = false
            model.closeWindow = { closed = true }
            model.to.typing = "ada@example.com"
            var saved: [[String]] = []
            model.saver = { draft in
                saved.append(draft.to)
                // What the field does as the cursor leaves it.
                model.to.commit()
                return SavedDraftData(draftId: "kept", unscheduled: nil)
            }
            if closing { await model.close() } else { #expect(await model.flush()) }
            #expect(model.isFinished && closed == closing && !model.closeFailed)
            #expect(saved == [["ada@example.com"]])
        }
    }

    /// The same in a window, whose field does it by itself.
    @Test func quittingWithAnAddressStillInItsFieldKeepsIt() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { model.stop() }
        model.autosaveDelay = .seconds(600)
        let (window, _) = try await shown(model)
        defer { window.close() }
        window.orderBack(nil)
        func fields(_ view: NSView) -> [NSTextField] {
            (view as? NSTextField).map { [$0] } ?? view.subviews.flatMap(fields)
        }
        for field in fields(try #require(window.contentView)) where field.isEditable && model.to.typing.isEmpty {
            guard window.makeFirstResponder(field), let editor = window.firstResponder as? NSTextView else { continue }
            editor.insertText("ada@example.com", replacementRange: NSRange(location: NSNotFound, length: 0))
            try await Task.sleep(for: .milliseconds(100))
            if model.to.typing.isEmpty { editor.selectAll(nil); editor.delete(nil) }
        }
        #expect(model.to.typing == "ada@example.com", "typed, and Return not pressed")
        var saved: [[String]] = []
        var chips: [Int] = []
        model.saver = { draft in
            saved.append(draft.to)
            // Long enough for the field to lose the cursor meanwhile.
            chips.append(model.to.chips.count)
            try await Task.sleep(for: .milliseconds(400))
            chips.append(model.to.chips.count)
            return SavedDraftData(draftId: "kept", unscheduled: nil)
        }
        #expect(await model.flush(), "nothing was lost, so the app may quit")
        #expect(saved == [["ada@example.com"]])
        #expect(chips == [1, 1], "a chip before the save, and nothing changed during it")
    }

    @Test func aSaveThatFailedOnQuitIsTriedAgain() async throws {
        let mail = try demo()
        defer { mail.close() }
        for closing in [false, true] {
            let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
            defer { model.stop() }
            model.autosaveJudge = { _ in true }
            model.autosaveDelay = .milliseconds(300)
            var tries = 0
            model.saver = { _ in
                tries += 1
                if tries == 1 { throw CancellationError() }
                return SavedDraftData(draftId: "kept", unscheduled: nil)
            }
            model.subject = "Kept in the end"
            if closing { await model.close() } else { #expect(await model.flush() == false) }
            #expect(tries == 1 && model.phase == .editing && model.hasUnsavedEdits)
            #expect(model.closeFailed == closing)
            try await until("the next try") { tries == 2 && !model.hasUnsavedEdits }
            #expect(!model.closeFailed, "saved after all")
        }
    }

    /// The first answer is held until a word is typed: the body made from the
    /// older words must not take the new one's place.
    func heldOnce(
        _ model: ComposeModel, _ run: @escaping @MainActor () async -> Void,
        install: (@escaping @MainActor (DraftData) async -> DraftData) -> Void,
        answer: @escaping @MainActor (DraftData) -> DraftData
    ) async throws {
        let (gate, release) = AsyncStream<Void>.makeStream()
        var asked = 0
        install { draft in
            asked += 1
            if asked == 1 { for await _ in gate { break } }
            return answer(draft)
        }
        model.body.insertText("before ")
        let running = Task { await run() }
        try await until("the question") { asked == 1 }
        model.body.select(NSRange(location: model.body.storage.length, length: 0))
        model.body.insertText("meanwhile")
        release.yield()
        await running.value
        #expect(asked == 2, "asked again for the words as they are")
        #expect(model.body.string.contains("before") && model.body.string.contains("meanwhile"))
    }

    @Test func wordsTypedWhileTheSenderChangesAreKept() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { model.stop() }
        model.autosaveDelay = .seconds(600)
        await model.start()
        let other = try #require(model.identities.first { $0.email != model.from })
        try await heldOnce(
            model, { await model.changeFrom(other) },
            install: { ask in model.identityChanger = { draft, _ in await ask(draft) } }
        ) { draft in
            var made = draft
            made.from = other.email
            made.account = other.account
            return made
        }
        #expect(model.from == other.email)
    }

    @Test func wordsTypedWhileTheFormatChangesAreKept() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { model.stop() }
        model.autosaveDelay = .seconds(600)
        try await heldOnce(
            model, { await model.switchFormat(to: .markdown) },
            install: { ask in model.formatChanger = { draft, _ in await ask(draft) } }
        ) { draft in
            var made = draft
            made.format = .markdown
            made.markdown = draft.html
            return made
        }
        #expect(model.format == .markdown)
    }

    @Test func wordsTypedWhileMarkdownIsStyledAreKept() async throws {
        let mail = try demo()
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { model.stop() }
        model.autosaveDelay = .seconds(600)
        try await heldOnce(
            model, { await model.formatTyped() },
            install: { ask in model.markdownStyler = { draft in await ask(draft) } }
        ) { $0 }
    }

    @Test func aChipOfAnotherComposerStaysThere() async throws {
        let mail = try demo()
        defer { mail.close() }
        let here = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        let there = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { here.stop(); there.stop() }
        for model in [here, there] { model.to.typing = "ada@example.com"; model.to.commit() }
        let drag = ChipDrag(composer: there.composer, field: 0, index: 0)
        #expect(!here.take(drag, into: .cc))
        #expect(here.to.chips.count == 1 && here.cc.chips.isEmpty)
        #expect(there.take(drag, into: .cc))
        #expect(there.to.chips.isEmpty && there.cc.chips.count == 1)
    }
}
