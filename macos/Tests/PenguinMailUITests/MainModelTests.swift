import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Several demo cores in one process share the demo's folders, so these
/// tests take turns.
@Suite(.serialized, .takesTurns) @MainActor
struct MainModelTests {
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

    func opened() async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        return (model, mail)
    }

    @Test func selectingTheInboxFillsTheList() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        #expect(!model.accounts.isEmpty)
        #expect(model.sidebar?.sections.isEmpty == false)
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        #expect(model.mailbox == .unified(standard: .inbox))
        #expect(!model.listTitle.isEmpty)
        #expect(model.listState == .loaded)
    }

    @Test func rowsOfTheMailboxLeftBehindNeverFillTheNextOne() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        let inbox = model.rows
        model.select(mailbox: .unified(standard: .sent))
        // Calls the core made before it heard of the click.
        model.apply(.replace(inbox))
        #expect(model.rows.isEmpty)
        model.apply(.setRows(inbox, title: "Inbox", more: true))
        #expect(model.rows.isEmpty && !model.hasMore)
        model.apply(.append(inbox, more: true))
        #expect(model.rows.isEmpty && !model.hasMore)
        try await until("the sent rows") { !model.rows.isEmpty }
        #expect(model.listTitle != "Inbox")
        #expect(model.listState == .loaded)
        // And a mailbox passed on the way to another one.
        model.select(mailbox: .unified(standard: .drafts))
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox again") { !model.rows.isEmpty }
        #expect(model.rows.map(\.key) == inbox.map(\.key))
    }

    @Test func archivingTheSelectedThreadSelectsTheNext() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count > 2 }
        let first = model.rows[0].key
        let second = model.rows[1].key
        model.select(thread: first)
        try await until("the conversation") { model.page != nil }
        await model.perform(.archive)
        #expect(model.selection == second)
        try await until("the archived row to leave") { !model.rows.contains { $0.key == first } }
        #expect(model.selection == second)
        try await until("the next conversation") { model.page != nil }
    }

    @Test func aJapaneseSubjectReachesTheRowUnchanged() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        // The thread is two days old, so it may be on a later page.
        while !model.rows.contains(where: { $0.subject == "会議の資料について" }) && model.hasMore {
            let have = model.rows.count
            model.loadMore()
            try await until("the next page") { model.rows.count > have || !model.hasMore }
        }
        let row = try #require(model.rows.first { $0.subject == "会議の資料について" })
        #expect(row.from == "أحمد المنصوري")
        model.select(thread: row.key)
        try await until("the Japanese page") { model.page?.html.contains("明日の会議の資料を添付します") == true }
    }

    @Test func aSidebarRefreshFollowsAccountsChanged() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let before = model.sidebarReads
        model.engineChanged(.accountsChanged)
        try await until("the sidebar read") { model.sidebarReads > before }
    }

    @Test func aSidebarRefreshFollowsLabelsChanged() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let before = model.sidebarReads
        model.engineChanged(.labelsChanged(account: 1))
        try await until("the sidebar read") { model.sidebarReads > before }
    }

    @Test func aFailedWriteIsSaidAsTheToast() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.engineChanged(.writeFailed(message: "Could not archive"))
        #expect(model.toast == "Could not archive")
    }

    /// Asks for the banner until the demo's sent mail is counted; the
    /// window hears no count events here.
    func bannerUp(_ model: MainModel) async throws {
        let limit = ContinuousClock.now + .seconds(60)
        while model.followUpBanner == nil {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for the follow-up banner")
                throw CancellationError()
            }
            await model.refreshFollowUpBanner()
            try await Task.sleep(for: .milliseconds(50))
        }
    }

    @Test func theFollowUpBannerShowsOverAllInboxesUntilHidden() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await bannerUp(model)
        #expect(model.followUpBanner == "3 sent messages have had no reply")
        model.reviewFollowUps()
        #expect(model.mailbox == .followUp, "Review shows Follow Up")
        #expect(model.followUpBanner == nil, "and the banner stays over All Inboxes")
        model.select(mailbox: .unified(standard: .inbox))
        try await bannerUp(model)
        model.hideFollowUpBanner()
        #expect(model.followUpBanner == nil)
        await model.refreshFollowUpBanner()
        #expect(model.followUpBanner == nil, "hidden until the next launch")
    }

    @Test func aNoticeIsSaidWithNothingToUndo() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count >= 2 }
        await model.perform(.archive, on: model.rows[0].key)
        #expect(model.undoToken != nil)
        model.engineChanged(.notice(line: "Made a folder called “Archive” on Fastmail for archived mail"))
        #expect(model.toast == "Made a folder called “Archive” on Fastmail for archived mail")
        #expect(model.undoToken == nil, "the notice's Undo would take back nothing it names")
    }

    @Test func aWaitingRuleThatWouldReplaceAScriptIsAsked() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.engineChanged(.rulesWouldReplace(account: 1, heading: "Replace “mine”?", body: "Why"))
        model.engineChanged(.rulesWouldReplace(account: 2, heading: "Replace “theirs”?", body: "Why too"))
        let ask = try #require(model.replaceAsk)
        #expect(ask.heading == "Replace “mine”?" && ask.body == "Why" && ask.account == 1)
        await model.answerReplace(ask, false)
        #expect(model.toast == nil, "Cancel sends nothing")
        let next = try #require(model.replaceAsk, "the second account's question waits its turn")
        #expect(next.account == 2)
        await model.answerReplace(ask, false)
        #expect(model.replaceAsk == next, "an answer to a question already gone changes nothing")
        await model.answerReplace(next, false)
        #expect(model.replaceAsk == nil)
    }

    @Test func aRewordedToastFollowsItsOwnToken() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count >= 2 }
        await model.perform(.archive, on: model.rows[0].key)
        let token = try #require(model.undoToken)
        model.engineChanged(.toastChanged(token: token, line: "Archived 2 conversations"))
        #expect(model.toast == "Archived 2 conversations")
        #expect(model.undoToken == token, "the reworded toast keeps its Undo")
        model.engineChanged(.toastChanged(token: token + 1000, line: "Not this one"))
        #expect(model.toast == "Archived 2 conversations", "another action's toast is not ours")
        model.engineChanged(.toastChanged(token: token, line: nil))
        #expect(model.toast == nil && model.undoToken == nil, "an action that changed nothing takes its toast down")
    }

    @Test func anOlderUndoDoesNotStayOnTheNextLine() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count >= 2 }
        let archive = { await model.perform(.archive, on: model.rows[0].key) }
        await archive()
        #expect(model.toastCanUndo)
        model.say("Template saved")
        #expect(!model.toastCanUndo, "a line from elsewhere has no Undo of the archive")
        await archive()
        model.say("Moved the event", button: .init(title: "Undo") {})
        #expect(!model.toastCanUndo, "an event's Undo offer stands alone")
        await archive()
        model.dismissToast()
        model.say("Copied")
        #expect(!model.toastCanUndo, "a toast once gone takes its Undo with it")
    }

    @Test func anAccountThatLeavesTakesItsRowsAndOpenThreadWithIt() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        let leaving = model.rows[0].account
        model.select(thread: model.rows[0].key)
        try await until("the conversation") { model.page != nil }
        model.apply(accounts: model.accounts.filter { $0.id != leaving })
        #expect(model.selection == nil)
        #expect(model.page == nil)
        #expect(!model.rows.contains { $0.account == leaving })
    }

    @Test func aThreadLeftBehindNeverShowsItsPage() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count > 1 }
        let first = model.rows[0].key
        let second = model.rows[1].key
        model.select(thread: first)
        model.select(thread: second)
        try await until("the second page") { model.page != nil }
        #expect(model.selection == second)
        // Whatever the first thread sends after this reaches no one.
        try await Task.sleep(for: .milliseconds(200))
        #expect(model.selection == second)
        let subject = try #require(model.rows.first { $0.key == first }?.subject)
        #expect(model.page?.html.contains(subject) != true || subject.isEmpty)
    }

    @Test func theReplyIsReadyAsSoonAsTheThreadIsSelected() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        var drafts: [DraftData] = []
        model.compose = { drafts.append($0) }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        model.select(thread: model.rows[0].key)
        // No wait for the page: the core picks the message to answer.
        await model.respond(.reply)
        #expect(drafts.count == 1)
        #expect(drafts.first?.replyTo?.threadId == model.rows[0].threadId)
        #expect(drafts.first?.replyTo?.messageId != nil)
    }

    @Test func aReplyOpensOnBlankLinesAboveTheQuote() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        var drafts: [DraftData] = []
        model.compose = { drafts.append($0) }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        model.select(thread: model.rows[0].key)
        await model.respond(.reply)
        let lines = ComposeModel.startingLines(of: try #require(drafts.first))
        func text(_ line: BodyLine) -> String { line.spans.map(\.text).joined() }
        #expect(lines.count > 2)
        #expect(text(lines[0]).isEmpty && text(lines[1]).isEmpty, "two lines to write on")
        #expect(!text(lines[2]).isEmpty, "the attribution comes after them")
        var saved = drafts[0]
        saved.draftId = "saved"
        let again = ComposeModel.startingLines(of: saved)
        #expect(again.count == lines.count - 2, "a saved draft opens as it was left")
    }

    @Test func aMailtoLinkOpensAFilledInDraft() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        var drafts: [DraftData] = []
        model.compose = { drafts.append($0) }
        await model.mailto("mailto:ann@example.org?subject=Hi%20there")
        #expect(drafts.first?.to.contains { $0.contains("ann@example.org") } == true)
        #expect(drafts.first?.subject == "Hi there")
    }

    @Test func theNextRowFollowsTheDirectionTheReaderWent() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count > 4 }
        let keys = model.rows.map(\.key)
        model.select(thread: keys[3])
        model.select(thread: keys[2])
        try await until("the conversation") { model.page != nil }
        await model.perform(.archive)
        // Going up, the settings default says to carry on up.
        #expect(model.selection == keys[1])
    }

    @Test func openingAnUnreadThreadReadsItsRowAndTheSidebar() async throws {
        // The host hands the engine's events to the model.
        let relay = ToModel()
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: relay)
        let model = MainModel(mail: mail)
        relay.model = model
        await model.start()
        defer { model.stop(); mail.close() }
        let inbox = MailboxKey.unified(standard: .inbox)
        // The first read of the sidebar comes after start() returns.
        try await until("the sidebar's first count") { model.unread(inbox) > 0 }
        let before = model.unread(inbox)
        // All Mail lists through its server, so the store's events alone
        // never redraw its rows.
        model.select(mailbox: .folder(account: 1, folder: .allMail))
        try await until("the rows") { model.rows.contains { $0.unread } }
        let key = try #require(model.rows.first { $0.unread }).key
        // There is no window here to say so, and only mail somebody is
        // looking at is marked read.
        model.conversation.isViewed = true
        model.select(thread: key)
        try await until("the row to turn read") { model.rows.first { $0.key == key }?.unread == false }
        try await until("the sidebar's count") { model.unread(inbox) < before }
    }

    @Test func aRowsMenuFollowsMailsOrderAndTheRowsState() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        // No answer from Rust yet: the entries carry the fallback words,
        // and the ones Rust gates by mailbox are left out.
        let model = MainModel(mail: mail)
        let unreadUnflagged = RowMenu.entries.map { $0.title(flagged: false, unread: true, in: model) }
        #expect(
            unreadUnflagged == [
                tr("Open in New Window"), tr("Reply"), tr("Reply All"), tr("Forward"), nil,
                tr("Mark as Read"), tr("Flag"), tr("Flag Color"), tr("Mute"), tr("Remind Me"), tr("Move to"), nil,
                tr("Archive"), tr("Junk"), tr("Move to Trash"), nil, nil,
            ])
        let readFlagged = RowMenu.entries.map { $0.title(flagged: true, unread: false, in: model) }
        #expect(readFlagged[5] == tr("Mark as Unread"))
        #expect(readFlagged[6] == tr("Unflag"))
    }

    @Test func aRowsMenuActsOnThatRowAndLeavesTheConversationShown() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        var drafts: [DraftData] = []
        model.compose = { drafts.append($0) }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { model.rows.count > 2 }
        let shown = model.rows[0].key
        let other = model.rows[2].key
        let flagged = model.rows[2].flagged
        model.select(thread: shown)
        try await until("the conversation") { model.page != nil }
        let page = try #require(model.page)
        await RowMenu.run(.action(.flag), on: other, in: model)
        try await until("the other row's flag") { model.rows.first { $0.key == other }?.flagged == !flagged }
        await RowMenu.run(.action(.reply), on: other, in: model)
        #expect(drafts.first?.replyTo?.threadId == other.threadId)
        await RowMenu.run(.action(.archive), on: other, in: model)
        try await until("the archived row to leave") { !model.rows.contains { $0.key == other } }
        // The reader stays where they were.
        #expect(model.selection == shown)
        #expect(model.page == page)
    }

    @Test func aSearchShowsWhatItFoundAndClearingItGoesBack() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let inbox = MailboxKey.unified(standard: .inbox)
        model.select(mailbox: inbox)
        try await until("the inbox rows") { !model.rows.isEmpty }
        let listed = model.rows.map(\.key)
        model.select(thread: model.rows[0].key)
        model.searchText = "hike"
        model.submitSearch()
        let searched = MailboxKey.search(query: "hike", account: nil)
        try await until("the search's rows") {
            model.mailbox == searched && model.rows.contains { $0.subject.contains("hike") }
        }
        // A search leaves the conversation, as the GTK window's does.
        #expect(model.selection == nil)
        let found = try #require(model.rows.first { $0.subject.contains("hike") })
        model.select(thread: found.key)
        try await until("the conversation found") { model.page != nil }
        model.searchText = ""
        try await until("the inbox again") { model.mailbox == inbox && model.rows.map(\.key) == listed }
    }

    @Test func choosingAMailboxEndsTheSearch() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        model.searchText = "hike"
        model.submitSearch()
        try await until("the search") { model.mailbox == .search(query: "hike", account: nil) }
        let sent = MailboxKey.unified(standard: .sent)
        model.select(mailbox: sent)
        #expect(model.searchText.isEmpty)
        try await until("Sent") { model.listState == .loaded && model.mailbox == sent }
        try await Task.sleep(for: .milliseconds(200))
        #expect(model.mailbox == sent)
    }

    @Test func aMessageOpensAndClosesFromItsHeader() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        model.select(thread: model.rows[0].key)
        try await until("the conversation") { model.page != nil }
        // The bodies may still be arriving as a second whole page, which
        // would take the patch's place. Wait for the page to hold still.
        var settled = try #require(model.page).id
        while true {
            try await Task.sleep(for: .milliseconds(400))
            let now = try #require(model.page).id
            if now == settled { break }
            settled = now
        }
        let page = try #require(model.page)
        let first = page.id
        let id = try #require(Self.firstMessage(in: page.html))
        model.toggle(message: id)
        try await until("the patch") { (model.patch?.id ?? 0) > first && model.patch?.articles.first?.messageId == id }
    }

    @Test func aMainWindowOpenedAgainShowsTheMessageItKeptSelected() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        let key = model.rows[0].key
        model.select(thread: key)
        try await until("the conversation") { model.page != nil }
        // Closing the window lets go of the conversation, and the Dock
        // icon opens the window again.
        model.stop()
        #expect(model.page == nil)
        await model.start()
        #expect(model.selection == key)
        try await until("the conversation again") { model.page != nil }
        // Clicking the row that is still selected opens nothing new, so the
        // pane has to be showing it already.
    }

    @Test func aNotificationOpensItsThreadInAWindowThatHasNotStarted() async throws {
        let (first, mail) = try await opened()
        first.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { first.rows.count > 1 }
        let key = first.rows[1].key
        first.stop()
        defer { mail.close() }
        // The host opens a new window and names the thread before the
        // window's view starts the model.
        let fresh = MainModel(mail: mail)
        fresh.reveal(thread: key)
        await fresh.start()
        defer { fresh.stop() }
        #expect(fresh.selection == key)
        #expect(fresh.mailbox == .unified(standard: .inbox))
        try await until("the conversation") { fresh.page != nil }
        try await until("the inbox rows") { !fresh.rows.isEmpty }
        #expect(fresh.selection == key)
    }

    /// Hands the engine's events to a model on the main actor, as the
    /// host does.
    final class ToModel: EngineListener, @unchecked Sendable {
        weak var model: MainModel?
        init(_ model: MainModel? = nil) { self.model = model }
        func changed(event: EngineEvent) {
            Task { @MainActor [weak model] in model?.engineChanged(event) }
        }
    }

    /// The id of the first message article of a page.
    static func firstMessage(in html: String) -> String? {
        guard let start = html.range(of: "id=\"m-") else { return nil }
        let rest = html[start.upperBound...]
        guard let end = rest.firstIndex(of: "\"") else { return nil }
        return String(rest[..<end])
    }

    @Test func anAccountIsNamedColoredAndRemovedThroughRustsWords() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let before = model.accounts
        let account = try #require(before.last)
        await model.beginRename(account: account.id)
        let naming = try #require(model.naming)
        #expect(naming.look.renameTitle == "Name This Account")
        naming.name = "Side project"
        await model.saveRename()
        #expect(model.naming == nil)
        let colors = await model.colorChoices()
        #expect(colors.count == 9)
        await model.setColor(account: account.id, index: 5)
        // The engine says the accounts changed; the test has no listener.
        model.engineChanged(.accountsChanged)
        try await until("the new name") { model.accounts.contains { $0.name == "Side project" } }
        await model.beginRemove(account: account.id)
        let removal = try #require(model.removing)
        #expect(removal.question.title == "Remove \(account.email)?")
        #expect(removal.question.confirm == "Remove")
        // Cancel leaves the account and the sheet goes.
        model.removing = nil
        #expect(model.accounts.count == before.count)
        await model.beginRemove(account: account.id)
        await model.confirmRemove()
        model.engineChanged(.accountsChanged)
        try await until("the account to go") { model.accounts.count == before.count - 1 || model.removing?.failure != nil }
    }

    /// Review Focus 3: the question is closed before the core answers.
    @Test func aRemovalClosedBeforeTheAnswerLeavesTheListAlone() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let account = try #require(model.accounts.last)
        await model.beginRemove(account: account.id)
        let sheet = try #require(model.removing)
        let removing = Task { await model.confirmRemove() }
        model.removing = nil
        await removing.value
        #expect(model.removing == nil, "a sheet that went stays gone")
        #expect(sheet.failure == nil || model.removing == nil)
    }
}

/// What the list's rows say and draw, as Rust words them.
@Suite(.serialized, .takesTurns) @MainActor
struct ThreadRowTests {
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

    @Test func aRowSpeaksRustsWords() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await until("the inbox rows") { !model.rows.isEmpty }
        let row = try #require(model.rows.first)
        #expect(!row.spoken.isEmpty)
        #expect(row.spoken.contains(row.subject))
        #expect(!row.dateWords.isEmpty, "Rust words the date; Swift formats none")
    }

    @Test func aFlagShowsInItsColor() {
        #expect(FlagTint.color(.red) != FlagTint.color(.blue))
        let all: [FlagColorKind] = [.red, .orange, .yellow, .green, .blue, .purple, .gray]
        #expect(Set(all.map { "\(FlagTint.color($0))" }).count == 7, "seven colors, seven tints")
    }

    @Test func aFaceArrivesForARowAndIsCachedByAddress() async throws {
        var asked: [String] = []
        let faces = Faces { email, dmarc in
            asked.append("\(email) \(dmarc)")
            return FaceData(mime: "image/png", bytes: Data([1, 2, 3]))
        }
        let avatar = AvatarData(hue: 1, initials: "MO", faceEmail: "mara@example.org", dmarcPassed: true)
        #expect(faces.image(for: avatar) == nil, "nothing is asked for by drawing")
        await faces.load(avatar)
        await faces.load(avatar)
        #expect(asked == ["mara@example.org true"], "one ask per address")
        #expect(faces.image(for: avatar)?.bytes == Data([1, 2, 3]))
        #expect(faces.anyFound)
        faces.forget()
        #expect(!faces.anyFound)
        await faces.load(avatar)
        #expect(asked.count == 2, "forgetting asks again")
    }

    @Test func turningAvatarsOffDropsTheColumn() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await until("the look") { model.listLook != nil }
        let faces = Faces { _, _ in FaceData(mime: "image/png", bytes: Data([1])) }
        let avatar = AvatarData(hue: 0, initials: "A", faceEmail: "a@example.org", dmarcPassed: false)
        await faces.load(avatar)
        model.faces = faces
        #expect(model.showsAvatarColumn, "Show Avatars is on and a face was found")
        model.listLook?.showAvatars = false
        #expect(!model.showsAvatarColumn)
    }
}

/// Several rows selected at once, and the list's filter and sort.
@Suite(.serialized, .takesTurns) @MainActor
struct ManySelectionTests {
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
        try await until("the inbox rows") { model.rows.count >= 3 }
        return (model, mail)
    }

    @Test func threeSelectedArchiveTogether() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let keys = model.rows.prefix(3).map(\.key)
        model.select(many: Set(keys))
        try await until("the page's words") { model.selectionFacts?.title == "3 Conversations Selected" }
        await model.perform(.archive, on: keys[0])
        try await until("the three rows to go") { keys.allSatisfy { model.row($0) == nil } }
        #expect(model.selected.isEmpty || model.selected.isDisjoint(with: keys))
    }

    @Test func aRowMenuOnASelectedRowActsOnTheSelection() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let keys = model.rows.prefix(3).map(\.key)
        model.select(many: Set(keys.prefix(2)))
        #expect(Set(model.targets(for: keys[1])) == Set(keys.prefix(2)))
        #expect(model.targets(for: keys[2]) == [keys[2]], "a row outside the selection acts alone")
        try await until("the facts") { model.selectionFacts != nil }
        let flags = model.flags(for: keys[0])
        #expect(flags.unread == model.selectionFacts?.anyUnread)
        #expect(flags.flagged == model.selectionFacts?.allFlagged)
    }

    @Test func unreadOnlyShowsOnlyUnreadRows() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let all = model.rows.count
        model.setFilter(ListFilterData(unread: true, flagged: false, attachments: false))
        try await until("only unread rows") { !model.rows.isEmpty && model.rows.count < all && model.rows.allSatisfy(\.unread) }
    }

    @Test func aSortChoiceIsSavedByRust() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.setSort(SortData(by: .from, reversed: false))
        try await until("the saved sort") {
            model.listLook?.sort.by == .from
        }
        let look = try await mail.listLook()
        #expect(look.sort.by == .from)
        model.setSort(SortData(by: .date, reversed: false))
    }

    @Test func aClosedListDropsAFilteredAnswer() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        let before = model.rows
        model.setFilter(ListFilterData(unread: true, flagged: false, attachments: false))
        model.stop()
        try await Task.sleep(for: .milliseconds(400))
        #expect(model.rows == before, "a window that closed takes no answer")
    }
}

/// Junk, Mute, flag colors, Remind Me, Delete Forever's question and the
/// words Rust gives each command.
@Suite(.serialized, .takesTurns) @MainActor
struct CommandTests {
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
        try await until("the inbox rows") { model.rows.count >= 3 }
        return (model, mail)
    }

    @Test func junkFromTheRowMenuMovesTheRowAndUndoes() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let key = model.rows[0].key
        try await until("Rust's words") { !model.commands.states.isEmpty }
        #expect(RowMenu.action(.junk).title(flagged: false, unread: false, in: model) == "Junk")
        await model.perform(.junk, on: key)
        try await until("the row to go") { model.row(key) == nil }
        await model.undo()
        try await until("the row to come back") { model.row(key) != nil }
    }

    @Test func aFlagColorIsSentAsChosen() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let key = model.rows[0].key
        await model.perform(.flagColor(color: .purple), on: key)
        try await until("a purple flag") { model.row(key)?.flag == .purple }
        await model.perform(.clearFlag, on: key)
        try await until("no flag") { model.row(key)?.flag == nil }
    }

    @Test func deleteForeverAsksInRustsWords() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let row = model.rows[0]
        await model.perform(.trash, on: row.key)
        try await until("the row to go") { model.row(row.key) == nil }
        model.select(mailbox: .folder(account: row.account, folder: .trash))
        try await until("the row in the Trash") { model.row(row.key) != nil }
        await model.perform(.deleteForever, on: row.key)
        let asked = try #require(model.question)
        #expect(!asked.heading.isEmpty && !asked.verb.isEmpty && asked.destructive)
        await model.answer(false)
        #expect(model.question == nil && model.row(row.key) != nil, "a no keeps the mail")
        await model.perform(.deleteForever, on: row.key)
        await model.answer(true)
        #expect(model.toast == "Deleted forever")
        try await until("the row to go for good") { model.row(row.key) == nil }
    }

    @Test func aStaleCommandsAnswerIsDropped() async throws {
        final class Calls { var count = 0 }
        let calls = Calls()
        let gate = AsyncStream<Void>.makeStream()
        let states = CommandStates { _, _ in
            calls.count += 1
            if calls.count == 1 {
                for await _ in gate.stream { break }
                return [CommandState(id: .archive, on: true, title: "old")]
            }
            return [CommandState(id: .archive, on: false, title: "new")]
        }
        states.refresh(keys: [], from: .unified(standard: .inbox))
        try await until("the first question") { calls.count == 1 }
        states.refresh(keys: [], from: .unified(standard: .inbox))
        try await until("the newer answer") { states.title(.archive, or: "") == "new" }
        gate.continuation.yield()
        try await Task.sleep(for: .milliseconds(100))
        #expect(states.title(.archive, or: "") == "new", "the older answer came late and is dropped")
    }

    @Test func aClosedCommandsAnswerIsDropped() async throws {
        let gate = AsyncStream<Void>.makeStream()
        let states = CommandStates { _, _ in
            for await _ in gate.stream { break }
            return [CommandState(id: .archive, on: true, title: "late")]
        }
        states.refresh(keys: [], from: .unified(standard: .inbox))
        states.close()
        gate.continuation.yield()
        try await Task.sleep(for: .milliseconds(100))
        #expect(states.states.isEmpty, "a window that closed hears no answer")
    }

    @Test func undoAfterAnActionTakesItBack() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let key = model.rows[0].key
        await model.perform(.archive, on: key)
        #expect(model.undoToken != nil, "Edit > Undo is on while an action can be taken back")
        try await until("the row to go") { model.row(key) == nil }
        await model.undo()
        #expect(model.undoToken == nil)
        try await until("the row to come back") { model.row(key) != nil }
    }

    @Test func theUndoKeyWalksBackThroughOlderActions() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let (first, second) = (model.rows[0].key, model.rows[1].key)
        await model.perform(.archive, on: first)
        await model.perform(.flagColor(color: .red), on: second)
        try await until("the row to go") { model.row(first) == nil }
        await model.undoLast()
        try await until("the flag to go") { model.row(second)?.flagged == false }
        #expect(model.row(first) == nil, "the newest one goes first")
        await model.undoLast()
        try await until("the row to come back") { model.row(first) != nil }
        #expect(!model.toastCanUndo)
    }

    @Test func aClosedWindowHearsNoLateActionAnswer() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        let key = model.rows[0].key
        let acting = Task { await model.perform(.archive, on: key) }
        model.stop()
        await acting.value
        #expect(model.toast == nil && model.undoToken == nil, "the action stands, and nobody is told")
    }
}

/// The sidebar as Rust words it.
@Suite(.serialized, .takesTurns) @MainActor
struct SidebarTests {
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
        try await until("the sidebar") { model.sidebar != nil }
        return (model, mail)
    }

    @Test func theSidebarDrawsRustsSections() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let sidebar = try #require(model.sidebar)
        #expect(sidebar.sections.map(\.title) == [tr("Favorites"), tr("Mailboxes")])
        #expect(sidebar.sections[0].rows.first?.key == .unified(standard: .inbox))
        #expect(sidebar.accounts.count >= 3)
        #expect(sidebar.accounts.allSatisfy { !$0.heading.title.isEmpty && !$0.rows.isEmpty })
    }

    @Test func aGroupRowCannotBeSelected() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        let group = SidebarRowData(
            key: .label(account: 1, id: "group"), title: "Work", account: "", spoken: "Work", depth: 1,
            icon: "folder-symbolic", color: nil, selectable: false, count: nil, muted: false, warning: false)
        model.select(row: group)
        #expect(model.mailbox == .unified(standard: .inbox), "a group holds only other folders")
        var folder = group
        folder.selectable = true
        folder.key = .folder(account: nil, folder: .trash)
        model.select(row: folder)
        #expect(model.mailbox == .folder(account: nil, folder: .trash))
    }

    @Test func tenEventsMakeAtMostTwoSidebarReads() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        try await Task.sleep(for: .milliseconds(300))
        let before = model.sidebarReads
        for _ in 0..<10 { model.engineChanged(.countsStale) }
        try await Task.sleep(for: .seconds(2))
        let reads = model.sidebarReads - before
        #expect(reads >= 1 && reads <= 2, "ten events asked for \(reads) reads")
    }

    @Test func aClosedWindowTakesNoLateSidebar() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        let before = model.sidebarReads
        let reading = Task { await model.refreshSidebar() }
        model.stop()
        await reading.value
        #expect(model.sidebarReads == before, "the read that finished after the close is dropped")
    }
}

/// What the sidebar's menus do.
@Suite(.serialized, .takesTurns) @MainActor
struct SidebarMenuTests {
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
        try await until("the sidebar and rows") { model.sidebar != nil && model.rows.count >= 3 }
        return (model, mail)
    }

    @Test func emptyTrashAsksThenSaysRustsLine() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let row = model.rows[0]
        await model.perform(.trash, on: row.key)
        try await until("the row to go") { model.row(row.key) == nil }
        let trash = MailboxKey.folder(account: row.account, folder: .trash)
        await model.menus.load(row: trash)
        let item = try #require(model.menus.rows[trash]?.first { $0.id == .emptyTrash })
        #expect(item.destructive)
        await model.menus.choose(item, row: trash)
        let asked = try #require(model.menus.emptying)
        #expect(asked.question.heading == tr("Empty Trash?"))
        await model.menus.answer(emptying: true)
        try await until("Rust's line") { model.toast?.contains("Trash") == true }
        #expect(model.menus.emptying == nil)
    }

    @Test func aNoToEmptyingChangesNothing() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let row = model.rows[0]
        await model.perform(.trash, on: row.key)
        let trash = MailboxKey.folder(account: row.account, folder: .trash)
        await model.menus.load(row: trash)
        let item = try #require(model.menus.rows[trash]?.first { $0.id == .emptyTrash })
        model.dismissToast()
        await model.menus.choose(item, row: trash)
        await model.menus.answer(emptying: false)
        #expect(model.menus.emptying == nil && model.toast == nil || model.toast?.contains("Deleted") == false)
    }

    @Test func markAllReadClearsTheInboxCount() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let inbox = MailboxKey.unified(standard: .inbox)
        try await until("an unread count") { model.unread(inbox) > 0 }
        await model.menus.load(row: inbox)
        let item = try #require(model.menus.rows[inbox]?.first { $0.id == .markAllRead })
        await model.menus.choose(item, row: inbox)
        try await until("the count to clear") { model.unread(inbox) == 0 }
        #expect(model.toast?.hasPrefix(tr("Marked")) == true)
        #expect(model.undoToken != nil, "one Undo for the whole run")
    }

    @Test func theAccountMenuIsRusts() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        let account = try #require(model.sidebar?.accounts.first).heading.account
        await model.menus.load(heading: account)
        let items = try #require(model.menus.headings[account])
        #expect(items.first?.id == .checkMail)
        #expect(items.last?.id == .removeAccount && items.last?.destructive == true)
        #expect(items.contains { $0.id == .signInAgain && $0.on })
    }

    @Test func aStaleMenuAnswerIsDropped() async throws {
        let (model, mail) = try await opened()
        defer { mail.close() }
        let inbox = MailboxKey.unified(standard: .inbox)
        let loading = Task { await model.menus.load(row: inbox) }
        model.stop()
        await loading.value
        #expect(model.menus.rows[inbox] == nil, "a window that closed keeps no late menu")
    }

    @Test func aSuggestionSearchesItsQuery() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        model.searchText = "invoice mara"
        try await until("Rust's suggestions") { model.suggestions.count >= 2 }
        let subject = try #require(model.suggestions.first)
        #expect(subject.label == "Subject contains “mara”" && subject.query == "invoice subject:mara")
        #expect(model.suggestions.contains { $0.query == "invoice from:mara.okafor@example.org" })
        // Choosing one puts its query in the field and searches it at once.
        let from = try #require(model.suggestions.first { $0.label.hasPrefix("From ") })
        model.searchText = from.query
        model.submitSearch()
        try await until("the search to show") { model.mailbox?.isSearch == true }
    }

    @Test func pickingAMailboxEndsTheSearchThroughRust() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        model.searchText = "hike"
        model.submitSearch()
        try await until("the search to show") { model.mailbox?.isSearch == true }
        model.select(mailbox: .unified(standard: .sent))
        #expect(model.searchText.isEmpty)
        try await until("Sent") { model.listState == .loaded && model.mailbox == .unified(standard: .sent) }
        // Whatever the search had in flight lands, and changes nothing.
        try await Task.sleep(for: .seconds(2))
        #expect(model.mailbox == .unified(standard: .sent), "the search put a mailbox back: \(String(describing: model.mailbox))")
        #expect(model.suggestions.isEmpty)
    }

    @Test func aLateSuggestionAfterAMailboxPickIsDropped() async throws {
        let (model, mail) = try await opened()
        defer { model.stop(); mail.close() }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox rows") { !model.rows.isEmpty }
        var release: CheckedContinuation<Void, Never>?
        model.suggester = { _ in
            await withCheckedContinuation { release = $0 }
            return [SuggestionData(label: "Late", query: "late")]
        }
        model.searchText = "hike"
        try await until("the suggestion to wait") { release != nil }
        model.select(mailbox: .unified(standard: .sent))
        release?.resume()
        try await Task.sleep(for: .milliseconds(300))
        #expect(model.suggestions.isEmpty, "a suggestion for a search that ended: \(model.suggestions)")
    }
}

