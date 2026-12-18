import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The composer against a demo core on its own thread. Several demo cores
/// in one process share the demo's folders, so these tests take turns.
@Suite(.serialized, .takesTurns) @MainActor
struct ComposeModelTests {
    /// Waits for `done`, which the main actor's turns make true, up to a
    /// generous limit so a failure is a message and not a hang.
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

    @Test func bold_and_a_link_round_trip_through_html() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let sending = SendingModel(mail: mail)
        var reopened: [DraftData] = []
        sending.reopen = { reopened.append($0) }

        var written = AttributedString("Hello ")
        var bold = AttributedString("bold")
        bold.inlinePresentationIntent = .stronglyEmphasized
        var link = AttributedString(" site")
        link.link = URL(string: "https://example.org/page")
        written += bold
        written += link

        var draft = try await mail.blank(account: nil)
        draft.to = ["ann@example.org"]
        draft.subject = "Round trip"
        draft.html = RichTextBridge.html(from: written)
        #expect(try await mail.send(draft: draft, when: .now, answer: nil) == .handed)
        try await until("the queued message") { sending.waiting != nil }
        await sending.undo()
        try await until("the reopened draft") { !reopened.isEmpty }

        // Rust has read the HTML into its own blocks and written it again.
        let back = RichTextBridge.attributed(fromHTML: reopened[0].html)
        let text = String(back.characters)
        #expect(text.contains("Hello bold site"))
        let strong = back.runs.filter { RichTextBridge.isBold($0) }
        #expect(strong.map { String(back[$0.range].characters) } == ["bold"])
        let linked = back.runs.filter { $0.link != nil }
        #expect(linked.map { String(back[$0.range].characters) } == [" site"])
        #expect(linked.first?.link == URL(string: "https://example.org/page"))
    }

    @Test func closing_with_text_saves_a_draft() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let draft = try await mail.blank(account: nil)
        let model = ComposeModel(mail: mail, draft: draft)
        let subject = "Closing keeps this \(UUID().uuidString.prefix(8))"
        model.subject = subject
        model.body.append(AttributedString("Some words the writer typed."))
        var closed = 0
        model.closeWindow = { closed += 1 }
        await model.close()
        #expect(model.savedDraftId != nil)

        // The saved draft is in the Drafts mailbox, which Rust lists.
        let listing = MainModel(mail: mail)
        await listing.start()
        defer { listing.stop() }
        listing.select(mailbox: .unified(standard: .drafts))
        try await until("the saved draft in Drafts") { listing.rows.contains { $0.subject == subject } }

        // The composer is gone: a call with its id is refused.
        await #expect(throws: FfiError.self) { _ = try await mail.check(draft: model.draftData()) }
    }

    @Test func anUntouchedComposerLeavesNoDraft() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        await model.close()
        #expect(model.savedDraftId == nil)
        await #expect(throws: FfiError.self) { _ = try await mail.check(draft: model.draftData()) }
    }

    @Test func send_without_recipients_shows_the_gate_reason() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        model.subject = "No one to send this to"
        var closed = 0
        model.closeWindow = { closed += 1 }
        await model.send()
        #expect(!model.problems.isEmpty)
        let asked = try await mail.check(draft: model.draftData())
        #expect(model.problems == asked)
        #expect(closed == 0)
        // Still open: it takes recipients and goes.
        model.to.typing = "ann@example.org"
        await model.send()
        #expect(model.problems.isEmpty)
        #expect(closed == 1)
    }

    @Test func undo_within_the_delay_reopens_the_draft() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let sending = SendingModel(mail: mail)
        var reopened: [DraftData] = []
        sending.reopen = { reopened.append($0) }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        model.to.typing = "ann@example.org"
        model.subject = "Take this back"
        model.body.append(AttributedString("Wrong attachment, sorry."))
        await model.send()
        try await until("the Undo offer") { sending.waiting != nil }
        // The delay is the person's setting, not a number here.
        #expect((sending.waiting?.seconds ?? 0) > 0)
        await sending.undo()
        try await until("the reopened draft") { !reopened.isEmpty }
        #expect(reopened[0].subject == "Take this back")
        #expect(reopened[0].to.contains { $0.contains("ann@example.org") })
        #expect(RichTextBridge.plain(fromHTML: reopened[0].html).contains("Wrong attachment, sorry."))
        #expect(sending.waiting == nil)
    }

    @Test func an_edit_saves_itself_after_the_pause() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        model.autosaveDelay = .milliseconds(50)
        #expect(model.savedDraftId == nil)
        model.subject = "Saves itself"
        try await until("the autosave") { model.savedDraftId != nil }
        try await until("the save to settle") { !model.hasUnsavedEdits }
        model.subject = "Saves itself again"
        #expect(model.hasUnsavedEdits)
        try await until("the second save") { !model.hasUnsavedEdits }
        await model.close()
    }

    @Test func two_saves_asked_together_make_one_draft() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        model.autosaveDelay = .seconds(600)
        model.subject = "Once"
        async let one: Void = model.save()
        async let two: Void = model.save()
        _ = await (one, two)
        let id = try #require(model.savedDraftId)
        model.subject = "Twice"
        await model.save()
        // The second save wrote over the first, as one draft.
        #expect(model.savedDraftId == id)
        await model.discard()
    }

    @Test func lists_quotes_and_marks_survive_the_bridge() {
        let html = "<p>Intro &amp; more</p><ul><li>one</li><li><del>two</del></li></ul>"
            + "<ol><li>first</li><li>second</li></ol><blockquote><p>quoted <code>x</code></p></blockquote>"
        let text = RichTextBridge.attributed(fromHTML: html)
        #expect(String(text.characters) == "Intro & more\n\n• one\n• two\n\n1. first\n2. second\n\n> quoted x")
        let back = RichTextBridge.html(from: text)
        #expect(back.contains("<ul><li>one</li><li><del>two</del></li></ul>"))
        #expect(back.contains("<ol><li>first</li><li>second</li></ol>"))
        #expect(back.contains("<blockquote><p>quoted <code>x</code></p></blockquote>"))
        #expect(back.contains("Intro &amp; "))
    }

    @Test func a_numbered_line_goes_out_with_the_number_that_was_typed() {
        // Rust's lists always count from 1, so a list starts there and
        // goes on one by one; any other numbered line stays text.
        let html = RichTextBridge.html(from: AttributedString("3. Foo\n4. Bar\n\n1. One\n2. Two\n5. Five"))
        #expect(html == "<p>3. Foo<br />4. Bar</p><ol><li>One</li><li>Two</li></ol><p>5. Five</p>")
        let quoted = RichTextBridge.html(from: AttributedString("1. One\n> 2. Two"))
        #expect(quoted == "<ol><li>One</li></ol><blockquote><p>2. Two</p></blockquote>")
    }

    @Test func a_picture_keeps_its_address() {
        let html = "<p>See <img src=\"cid:abc\" alt=\"logo\" /></p>"
        let text = RichTextBridge.attributed(fromHTML: html)
        #expect(String(text.characters) == "See [logo]")
        #expect(RichTextBridge.html(from: text).contains("<img src=\"cid:abc\" alt=\"logo\" />"))
    }

    @Test func the_toolbar_changes_the_selected_lines_and_words() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        model.autosaveDelay = .seconds(600)
        model.body = AttributedString("alpha\nbeta")
        model.selection = AttributedTextSelection(range: model.body.startIndex..<model.body.endIndex)
        model.toggle(list: .numbers)
        #expect(String(model.body.characters) == "1. alpha\n2. beta")
        #expect(RichTextBridge.html(from: model.body) == "<ol><li>alpha</li><li>beta</li></ol>")
        model.toggle(list: .numbers)
        #expect(String(model.body.characters) == "alpha\nbeta")

        let word = model.body.startIndex..<model.body.characters.index(model.body.startIndex, offsetBy: 5)
        model.selection = AttributedTextSelection(range: word)
        #expect(!model.isActive(.bold))
        model.toggle(.bold)
        #expect(model.isActive(.bold))
        #expect(RichTextBridge.html(from: model.body) == "<p><strong>alpha</strong><br />beta</p>")
        model.toggle(.bold)
        #expect(!model.isActive(.bold))
        model.selection = AttributedTextSelection(range: word)
        model.setLink(URL(string: "https://example.org"))
        #expect(model.selectedLink == URL(string: "https://example.org"))
        await model.discard()
    }

    @Test func code_does_not_leak_past_a_code_block() {
        let text = RichTextBridge.attributed(fromHTML: "<pre><code>x</code></pre><p>y</p>")
        let html = RichTextBridge.html(from: text)
        #expect(html == "<p><code>x</code></p><p>y</p>")
    }

    @Test func reverting_an_opened_draft_after_an_autosave_keeps_it() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let first = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        first.subject = "Opened on this"
        await first.close()
        let id = try #require(first.savedDraftId)

        var draft = try await mail.blank(account: nil)
        draft.subject = "Opened on this"
        draft.draftId = id
        let model = ComposeModel(mail: mail, draft: draft)
        model.autosaveDelay = .milliseconds(30)
        model.subject = "Opened on this, and more"
        try await until("the autosave") { model.savedDraftId != nil }
        try await until("the save to settle") { !model.hasUnsavedEdits }
        model.subject = "Opened on this"
        await model.close()
        // Saved, not discarded: the draft it wrote over the old one stays.
        #expect(model.savedDraftId != nil)
        #expect(model.phase == .closed)
    }

    @Test func a_failed_final_save_keeps_the_window_until_discard() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        model.autosaveDelay = .seconds(600)
        var closed = 0
        model.closeWindow = { closed += 1 }
        // The core lets the composer go behind the window's back, so a
        // save is refused.
        try await mail.closeComposer(draft: model.draftData())
        model.subject = "Cannot be saved"
        await model.close()
        #expect(closed == 0)
        #expect(model.phase == .editing)
        #expect(model.closeFailed)
        #expect(model.notice != nil)
        await model.discard()
        #expect(closed == 1)
        #expect(model.isFinished)
    }

    @Test func an_older_message_going_leaves_a_newer_ones_undo() {
        let model = SendingModel(mail: try! PenguinMail.openOnOwnThread(demo: true, listener: Deaf()))
        defer { model.stop() }
        model.apply(.queued(seconds: 60, token: 1))
        model.apply(.queued(seconds: 60, token: 2))
        model.apply(.sent("Message sent"))
        #expect(model.waiting?.token == 2)
    }

    @Test func quitting_keeps_what_was_written_and_forgets_what_was_not() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let untouched = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        #expect(await untouched.flush())
        #expect(untouched.savedDraftId == nil)

        let written = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        written.autosaveDelay = .seconds(600)
        written.subject = "Kept at quit"
        #expect(await written.flush())
        #expect(written.savedDraftId != nil)
        await #expect(throws: FfiError.self) { _ = try await mail.check(draft: written.draftData()) }

        let lost = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        lost.autosaveDelay = .seconds(600)
        try await mail.closeComposer(draft: lost.draftData())
        lost.subject = "Cannot be kept"
        #expect(await lost.flush() == false)
    }

    /// Cc always shows, as in Mail; Bcc only for a draft that has one,
    /// until the writer asks for it.
    @Test func the_bcc_row_shows_for_a_draft_with_bcc() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        var draft = try await mail.blank(account: nil)
        draft.cc = ["ann@example.org"]
        #expect(ComposeModel(mail: mail, draft: draft).showsBcc == false)
        draft.bcc = ["bob@example.org"]
        #expect(ComposeModel(mail: mail, draft: draft).showsBcc == true)
    }

    // MARK: The send gate's questions and Send Later

    func promising(_ mail: PenguinMail) async throws -> DraftData {
        var draft = try await mail.blank(account: nil)
        draft.to = ["ann@example.org"]
        draft.subject = "Contract"
        draft.html = "<p>Please see attached.</p>"
        return draft
    }

    @Test func aMessageThatPromisesAFileAsksAndAddAttachmentOpensThePanel() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await promising(mail))
        var panels = 0
        model.chooseFiles = {
            panels += 1
            return []
        }
        await model.send()
        #expect(model.question?.kind == .missingFile)
        #expect(model.phase == .editing)
        await model.stayAndFix()
        #expect(model.question == nil)
        #expect(panels == 1)
    }

    @Test func sendAnywayHandsItOver() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await promising(mail))
        var closed = 0
        model.closeWindow = { closed += 1 }
        await model.send()
        #expect(model.question != nil)
        await model.goAnyway()
        #expect(model.phase == .handed)
        #expect(model.question == nil)
        #expect(closed == 1)
    }

    @Test func sendLaterCarriesTheChosenTime() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await promising(mail))
        var asked: [SendWhenData] = []
        model.sender = { _, when, _ in
            asked.append(when)
            return .handed
        }
        let date = Date().addingTimeInterval(7200)
        await model.schedule(at: date)
        #expect(asked == [.at(millis: Int64(date.timeIntervalSince1970 * 1000))])
        #expect(model.choosingTime == false)
        #expect(model.phase == .handed)
    }

    @Test func theTimeSheetOffersRustsPresets() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await promising(mail))
        await model.start()
        #expect(model.laterChoices.count >= 2)
        #expect(model.laterChoices.allSatisfy { $0.label.hasPrefix(tr("Send {when}").prefix(4)) })
    }

    @Test func aClosedComposerDropsAHeldQuestion() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await promising(mail))
        // Rust's question is held until the window has closed.
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.sender = { _, _, _ in
            for await _ in gate { break }
            return .ask(
                question: SendQuestion(
                    kind: .missingFile, title: "t", detail: "d", safe: "s", go: "g"))
        }
        let sending = Task { await model.send() }
        try await until("the send to reach Rust") { model.phase == .sending }
        await Task.yield()
        model.stop()
        release.yield()
        await sending.value
        #expect(model.question == nil, "a closed window keeps no late question")
    }

    @Test func aClosedSendLaterSheetDropsItsAnswer() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await promising(mail))
        var closed = 0
        model.closeWindow = { closed += 1 }
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.sender = { _, _, _ in
            for await _ in gate { break }
            return .handed
        }
        model.choosingTime = true
        let scheduling = Task { await model.schedule(at: Date().addingTimeInterval(7200)) }
        try await until("the send to reach Rust") { model.phase == .sending }
        await Task.yield()
        model.stop()
        release.yield()
        await scheduling.value
        #expect(closed == 0, "a window that went has nothing to close")
        #expect(model.choosingTime == false)
    }

    // MARK: The offer to save a send's new recipients

    func offer() -> SaveOfferData {
        SaveOfferData(
            account: 1, title: "Save Nina New to contacts in Fastmail?",
            people: ["Nina New <nina@newplace.example>"])
    }

    @Test func savingTheOfferSaysWhoWasSaved() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let sending = SendingModel(mail: mail)
        defer { sending.stop() }
        sending.saver = { _ in SavedData(line: "Saved Nina New to contacts in Fastmail", saved: true) }
        sending.apply(.offered("Message sent", offer()))
        #expect(sending.offering != nil)
        #expect(sending.notice == "Message sent")
        await sending.saveOffer()
        #expect(sending.offering == nil)
        #expect(sending.notice == "Saved Nina New to contacts in Fastmail")
    }

    @Test func closingTheOfferTakesItAway() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let sending = SendingModel(mail: mail)
        defer { sending.stop() }
        sending.apply(.offered("Message sent", offer()))
        sending.closeOffer()
        #expect(sending.offering == nil)
        #expect(sending.notice == nil)
    }

    @Test func aTimedOutOfferGoesAndAReadOneStays() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let sending = SendingModel(mail: mail)
        defer { sending.stop() }
        sending.offerSeconds = (0.1, 0.1)
        sending.hovering = true
        sending.apply(.offered("Message sent", offer()))
        try await Task.sleep(for: .milliseconds(450))
        #expect(sending.offering != nil, "a pointer over the offer keeps it")
        sending.hovering = false
        try await until("the offer to time out") { sending.offering == nil }
        #expect(sending.notice == nil)
    }

    @Test func anOfferAnsweredAfterTheAppCoreWentIsDropped() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let sending = SendingModel(mail: mail)
        let (gate, release) = AsyncStream<Void>.makeStream()
        sending.saver = { _ in
            for await _ in gate { break }
            return SavedData(line: "Saved", saved: true)
        }
        sending.apply(.offered("Message sent", offer()))
        let saving = Task { await sending.saveOffer() }
        await Task.yield()
        sending.stop()
        release.yield()
        await saving.value
        #expect(sending.notice == "Message sent", "a stopped model says nothing more")
    }

    // MARK: The From row

    @Test func theFromRowSaysWhatTheAddressTakes() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { model.stop() }
        await model.start()
        let row = try #require(model.fromRow)
        #expect(row.base == model.from)
        #expect(row.suffix.isEmpty && !row.suffixes && !row.masks && !row.masked)
    }

    @Test func anAccountThatMakesNoMaskedAddressesSaysSo() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { model.stop() }
        let before = model.from
        await model.makeMaskedAddress()
        #expect(model.notice?.hasPrefix("Could not make a masked address: ") == true)
        #expect(model.from == before)
    }

    @Test func aClosedComposerDropsAHeldAddress() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let draft = try await mail.blank(account: nil)
        let model = ComposeModel(mail: mail, draft: draft)
        let (gate, release) = AsyncStream<Void>.makeStream()
        var late = draft
        late.from = "late+news@example.com"
        let answer = late
        model.addressMaker = { _, _ in
            for await _ in gate { break }
            return answer
        }
        let before = model.from
        let moving = Task { await model.useSuffix("+news") }
        await Task.yield()
        model.stop()
        release.yield()
        await moving.value
        #expect(model.from == before, "a closed window takes no late address")
    }
}
