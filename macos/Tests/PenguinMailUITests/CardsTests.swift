import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The find bar's count, the translation card and the read receipt card.
@Suite(.serialized, .takesTurns) @MainActor
struct CardsTests {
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

    func shown(_ subject: String) async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        try await until("rows") { model.sidebar != nil && model.rows.count >= 3 }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox") { model.listState == .loaded && !model.rows.isEmpty }
        let row = try #require(model.rows.first { $0.subject == subject })
        model.select(thread: row.key)
        try await until("the page") { model.conversation.page != nil }
        return (model, mail)
    }

    @Test func findSaysRustsCount() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let find = FindModel(mail: mail)
        var asked: [(String, Bool, Bool)] = []
        find.use(
            FindEngine(
                find: { query, forward, caseSensitive in
                    asked.append((query, forward, caseSensitive))
                    return true
                },
                count: { _, _ in 12 },
                clear: {}))
        find.open()
        find.query = "rent"
        await find.search()
        #expect(find.label == "1 of 12 matches")
        await find.step(forward: true)
        #expect(find.label == "2 of 12 matches")
        // Back past the first match wraps to the last.
        await find.step(forward: false)
        await find.step(forward: false)
        #expect(find.label == "12 of 12 matches")
        // A capital in the query asks for that capital, and the engine hears it.
        find.query = "Rent"
        await find.search()
        #expect(asked.last?.2 == true)
        find.query = "rent"
        await find.search()
        #expect(asked.last?.2 == false)
        find.close()
        #expect(find.label == "" && !find.isOpen)
    }

    @Test func aSearchThatFindsNothingSaysSo() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let find = FindModel(mail: mail)
        find.use(FindEngine(find: { _, _, _ in false }, count: { _, _ in 0 }, clear: {}))
        find.query = "zebra"
        await find.search()
        #expect(find.label == "No matches")
        // Stepping with no match goes nowhere.
        await find.step(forward: true)
        #expect(find.label == "No matches")
    }

    @Test func aNewConversationTakesTheTranslationCardAway() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        let card = TranslationCardData(
            title: "This message is in English", line: "", problem: false, button: "Translate",
            enabled: true, never: NeverTranslateData(title: "Never Translate English", language: "en"))
        conversation.apply(.translation(card))
        #expect(conversation.translation == card)
        let other = try #require(model.rows.first { $0.subject != "Photos from the lake" })
        model.select(thread: other.key)
        try await until("the card to go") { conversation.translation == nil }
    }

    @Test func aClosedConversationDropsTheNeverTranslateNote() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var release: CheckedContinuation<Void, Never>?
        conversation.neverTranslator = { handle, language in
            let answer = try await handle.neverTranslate(language: language)
            await withCheckedContinuation { release = $0 }
            return answer
        }
        var said: [String] = []
        conversation.say = { said.append($0) }
        let asking = Task { await conversation.neverTranslate("fr") }
        try await until("the answer to wait") { release != nil }
        conversation.leave()
        release?.resume()
        await asking.value
        #expect(conversation.neverNote == nil, "an Undo for a conversation that left")
        #expect(said.isEmpty)
    }

    @Test func aReceiptIsAnsweredOnce() async throws {
        let (model, mail) = try await shown("Seed order")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the receipt card") {
            conversation.page?.html.contains("mailrs:receipt/send/") == true
                || conversation.patch.map { $0.articles.contains { $0.html.contains("mailrs:receipt/send/") } } == true
        }
        let marker = "mailrs:receipt/send/"
        // The card comes in a patch to the article it sits in, or in the page.
        let html =
            conversation.patch?.articles.map(\.html).first { $0.contains(marker) }
            ?? conversation.page?.html ?? ""
        let start = try #require(html.range(of: marker))
        let id = String(html[start.upperBound...].prefix { $0 != "\"" })
        let message = id.removingPercentEncoding ?? id
        conversation.answerReceipt(message, send: true)
        conversation.answerReceipt(message, send: true)
        try await until("the card to go") {
            let latest = conversation.patch?.articles.last { $0.messageId == message }?.html ?? conversation.page?.html ?? ""
            return !latest.contains(marker)
        }
    }

    @Test func theSealFollowsTheConversationOnScreen() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        let seal = SealData(
            title: "Signed by Ada Lovelace <ada@example.test>",
            detail: "This is one of your own keys.", tone: .good, toneName: "Checked")
        conversation.apply(.seal(seal))
        #expect(conversation.seal == seal)
        let other = try #require(model.rows.first { $0.subject != "Photos from the lake" })
        model.select(thread: other.key)
        try await until("the seal to go") { conversation.seal == nil }
    }

    @Test func theInvitationCardFollowsRust() async throws {
        let (model, mail) = try await shown("Invitation: Offline editor design review")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the invitation card") { conversation.invitation != nil }
        let card = try #require(conversation.invitation)
        #expect(card.title == "Offline editor design review")
        #expect(card.answerable)
        #expect(card.answers.map(\.kind) == [.yes, .maybe, .no])
        let other = try #require(model.rows.first { $0.subject != "Invitation: Offline editor design review" })
        model.select(thread: other.key)
        try await until("the card to go") { conversation.invitation == nil }
    }

    @Test func aNoToAWholeSeriesIsAskedAboutFirst() async throws {
        let (model, mail) = try await shown("Updated invitation: Sprint planning")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the invitation card") { conversation.invitation != nil }
        var said: [String] = []
        conversation.say = { said.append($0) }
        await conversation.pressInvitation(.no, series: true, note: "Sorry")
        let ask = try #require(conversation.declining)
        #expect(ask.line.contains("of this series?") && ask.note == "Sorry")
        #expect(said.isEmpty, "nothing goes out before the person says so")
        await conversation.answerDecline(false)
        #expect(conversation.declining == nil && said.isEmpty)
        await conversation.pressInvitation(.no, series: true)
        await conversation.answerDecline(true)
        #expect(said.count == 1)
        // One meeting is a small answer.
        await conversation.pressInvitation(.no)
        #expect(conversation.declining == nil && said.count == 2)
    }

    @Test func acceptingSaysRustsLine() async throws {
        let (model, mail) = try await shown("Invitation: Offline editor design review")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the invitation card") { conversation.invitation != nil }
        var said: [String] = []
        conversation.say = { said.append($0) }
        await conversation.answerInvitation(.yes)
        #expect(said.last?.hasPrefix("Replied Yes.") == true, "\(said)")
        try await until("the pressed answer") {
            conversation.invitation?.answers.contains { $0.pressed && $0.kind == .yes } == true
        }
        #expect(conversation.invitation?.went != nil)
    }

    @Test func aProposalSendsTheChosenTime() async throws {
        let (model, mail) = try await shown("Invitation: Offline editor design review")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the invitation card") { conversation.invitation != nil }
        let card = try #require(conversation.invitation)
        // One of Rust's times, as the menu hands it back.
        let at = try #require(card.proposals.compactMap(\.at).first)
        var said: [String] = []
        conversation.say = { said.append($0) }
        await conversation.proposeInvitation(at: Date(timeIntervalSince1970: Double(at) / 1000))
        #expect(said.last == "New time proposed. The organizer decides.", "\(said)")
        // Pick a Time has no time of its own: the person picks it.
        #expect(card.proposals.last?.at == nil)
    }

    @Test func aPassSheetDrawsRustsModules() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        // A code of three modules on a side, dark on the diagonal.
        let leg = PassLegData(
            name: "BA 117, LHR → JFK", width: 3,
            modules: [true, false, false, false, true, false, false, false, true],
            label: "Boarding pass code for BA 117, LHR → JFK")
        conversation.carder = { _, _ in .pass(legs: [leg], quiet: 4) }
        await conversation.cardAction("mailrs:card/pass/1")
        let sheet = try #require(conversation.pass)
        #expect(sheet.legs == [leg] && sheet.quiet == 4)
        let renderer = ImageRenderer(content: PassCode(leg: leg, quiet: 4))
        renderer.scale = 1
        let image = try #require(renderer.cgImage)
        // (3 + 2 * 4) modules a side, three points each at least.
        #expect(image.width >= 33 && image.width == image.height)
        let data = try #require(image.dataProvider?.data as Data?)
        #expect(data.contains(where: { $0 == 0 }), "no dark module was drawn")
        #expect(data.contains(where: { $0 == 255 }), "no white square was drawn")
    }

    @Test func aClosedConversationDropsTheCard() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var release: CheckedContinuation<Void, Never>?
        conversation.carder = { _, _ in
            await withCheckedContinuation { release = $0 }
            return .said(line: "Card reported", undo: 7)
        }
        var said: [String] = []
        conversation.say = { said.append($0) }
        let asking = Task { await conversation.cardAction("mailrs:card/report/1") }
        try await until("the answer to wait") { release != nil }
        conversation.leave()
        release?.resume()
        await asking.value
        #expect(conversation.cardUndo == nil, "an Undo for a conversation that left")
        #expect(said.isEmpty)
    }

    @Test func showInCalendarAsksRustAndRaisesTheMainWindow() async throws {
        let (model, mail) = try await shown("Invitation: Offline editor design review")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the card to offer Show in Calendar") { conversation.invitation?.calendar == .show }
        var raised = 0
        conversation.calendarShown = { raised += 1 }
        await conversation.showInCalendar()
        #expect(raised == 1, "the window comes forward once Rust shows the event")
        // Rust put the Calendar on screen; the switch reads it.
        await model.spaces.refresh()
        #expect(model.spaces.data?.shown == .calendar)
        try await leaveOnMail(model.spaces)
    }

    @Test func aBookingCardsShowRaisesTheMainWindowToo() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var raised = 0
        conversation.calendarShown = { raised += 1 }
        conversation.carder = { _, _ in .shown }
        await conversation.cardAction("mailrs:card/show/1")
        #expect(raised == 1)
    }

    @Test func aClosedConversationShowsNothingInTheCalendar() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var raised = 0
        conversation.calendarShown = { raised += 1 }
        // Show in Calendar on the event card, answered after the person left.
        var release: CheckedContinuation<Void, Never>?
        conversation.shower = { _ in
            await withCheckedContinuation { release = $0 }
            return true
        }
        let asking = Task { await conversation.showInCalendar() }
        try await until("the answer to wait") { release != nil }
        conversation.leave()
        release?.resume()
        await asking.value
        #expect(raised == 0, "the calendar is not shown for a conversation that left")
    }

    @Test func aClosedConversationShowsNothingForABookingCard() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var raised = 0
        conversation.calendarShown = { raised += 1 }
        var release: CheckedContinuation<Void, Never>?
        conversation.carder = { _, _ in
            await withCheckedContinuation { release = $0 }
            return .shown
        }
        let asking = Task { await conversation.cardAction("mailrs:card/show/1") }
        try await until("the card answer to wait") { release != nil }
        conversation.leave()
        release?.resume()
        await asking.value
        #expect(raised == 0)
    }

    @Test func grantAccessAsksWithRustsWords() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        let ask = PermissionAskData(
            account: 3, heading: "Allow calendar access", body: "Rust's words", browser: .google)
        conversation.accessor = { _ in ask }
        var asked: [PermissionAskData] = []
        conversation.permissionAsked = { asked.append($0) }
        await conversation.grantCalendarAccess()
        #expect(asked == [ask], "the sheet reads what Rust said, nothing of Swift's")
        // An account with nothing to ask puts no sheet up.
        conversation.accessor = { _ in nil }
        await conversation.grantCalendarAccess()
        #expect(asked.count == 1)
    }

    @Test func removeFromCalendarShowsRustsUndo() async throws {
        let (model, mail) = try await shown("Your booking is confirmed")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        // The card comes with the page or as a patch to it.
        func html() -> String {
            (conversation.page?.html ?? "") + (conversation.patch?.articles.map(\.html).joined() ?? "")
        }
        try await until("the booking card") { html().contains("mailrs:card/calendar/") }
        let page = html()
        let marker = try #require(page.range(of: "mailrs:card/calendar/"))
        let id = page[marker.upperBound...].prefix(while: \.isNumber)
        // File the stay, then take it off again.
        await conversation.cardAction("mailrs:card/calendar/\(id)")
        if let choice = conversation.calendarChoice, let first = choice.targets.first {
            await conversation.addBooking(choice.booking, to: first)
        }
        await conversation.cardAction("mailrs:card/remove/\(id)")
        try await until("Rust's Undo offer in the toast bar") { model.toastButton?.title == "Undo" }
        #expect(model.toast?.isEmpty == false)
        try await leaveOnMail(model.spaces)
    }

    @Test func remindOnACardSaysRustsLine() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        let outcome = ActOutcome(
            toast: "Reminder set for Wednesday 9:00", undo: 5, moveOn: true, next: nil,
            question: nil, grant: nil, callOff: nil)
        conversation.carder = { _, _ in .acted(outcome: outcome) }
        var acted: [ActOutcome] = []
        conversation.acted = { acted.append($0) }
        await conversation.cardAction("mailrs:card/remind/1")
        #expect(acted == [outcome], "its words, its Undo and its step past the conversation")
    }

    @Test func aGuestsLineIsRusts() async throws {
        let (model, mail) = try await shown("Invitation: Offline editor design review")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the guests") { conversation.invitation?.guests != nil }
        let rows = try #require(conversation.invitation?.guests?.rows)
        #expect(!rows.isEmpty)
        // The card draws `line`; Swift joins no name and answer of its own.
        for row in rows { #expect(row.line == "\(row.name): \(row.said)") }
    }

    @Test func theEventCardAndThePassRenderForALook() async throws {
        let (model, mail) = try await shown("Invitation: Offline editor design review")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the invitation card") { conversation.invitation != nil }
        let card = try #require(conversation.invitation)
        let actions = EventCardActions(
            answer: { _, _, _ in }, propose: { _, _ in }, add: { _, _ in }, openInCalendar: {}, open: { _ in })
        let view = EventCard(card: card, model: actions).frame(width: 640).environment(\.colorScheme, .light)
        let renderer = ImageRenderer(content: view)
        renderer.scale = 2
        let image = try #require(renderer.nsImage)
        #expect(image.size.width >= 640 && image.size.height > 60)
        let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] ?? NSTemporaryDirectory()
        func write(_ image: NSImage, _ name: String) throws {
            let tiff = try #require(image.tiffRepresentation)
            let png = try #require(NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]))
            try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent(name))
        }
        try write(image, "event-card.png")
        // Show in Calendar and the Grant Access line, as Rust's flags set them.
        var on = card
        on.calendar = .show
        on.access = true
        let shownView = EventCard(card: on, model: actions).frame(width: 640).environment(\.colorScheme, .light)
        let shownRenderer = ImageRenderer(content: shownView)
        shownRenderer.scale = 2
        try write(try #require(shownRenderer.nsImage), "event-card-show.png")
        let leg = PassLegData(
            name: "BA 117, LHR → JFK", width: 5,
            modules: (0..<25).map { ($0 * 7) % 3 == 0 }, label: "code")
        let pass = ImageRenderer(content: PassSheet(pass: PassSheetData(legs: [leg], quiet: 4)) {})
        pass.scale = 2
        try write(try #require(pass.nsImage), "pass-sheet.png")
    }

    @Test func unsubscribeAsksThenSaysRustsLine() async throws {
        let (model, mail) = try await shown("Three things to do with a glut of tomatoes")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the list band") { conversation.listBand }
        var said: [String] = []
        conversation.say = { said.append($0) }
        await conversation.unsubscribe()
        let question = try #require(conversation.unsubscribing)
        #expect(question.heading == "Unsubscribe from Cedar Kitchen?")
        #expect(question.lines.first?.text == "ask the sender to take you off the list")
        #expect(said.isEmpty, "nothing is left before the person says yes")
        await conversation.answerUnsubscribe(true)
        #expect(said == ["Unsubscribed from Cedar Kitchen"], "\(said)")
        #expect(conversation.unsubscribing == nil)
        try await until("the band to go") { !conversation.listBand }
    }

    @Test func aPageListOpensTheBrowserAfterAsking() async throws {
        let (model, mail) = try await shown("20% off travel guides this weekend")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the list band") { conversation.listBand }
        var opened: [URL] = []
        conversation.openLink = { opened.append($0) }
        await conversation.unsubscribe()
        #expect(conversation.unsubscribing?.lines.first?.text == "open the page in the browser")
        #expect(opened.isEmpty)
        await conversation.answerUnsubscribe(true)
        #expect(opened.count == 1 && opened[0].path.hasSuffix("/linden-books"), "\(opened)")
    }

    @Test func aPageThatWillBeLoadedAsksBeforeAnythingIsContacted() async throws {
        let (model, mail) = try await shown("20% off travel guides this weekend")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var steps: [UnsubscribeStep] = [
            .loadPage(
                heading: "Load Unsubscribe Pages?", body: "Loading these pages contacts their servers.",
                url: "https://lists.example/leave", verb: "Load Pages"),
            .confirm(
                heading: "Unsubscribe from Linden Books?", body: nil,
                lines: [UnsubscribeLineData(name: "Linden Books", text: "press “Unsubscribe” on lists.example", request: nil)],
                verb: "Unsubscribe"),
            .said(line: "Unsubscribed from Linden Books"),
        ]
        conversation.leaver = { _, _ in steps.removeFirst() }
        var said: [String] = []
        conversation.say = { said.append($0) }
        conversation.unsubscribing = UnsubscribeQuestion(heading: "", body: nil, lines: [], verb: "")
        await conversation.answerUnsubscribe(true)
        let consent = try #require(conversation.unsubscribing)
        #expect(consent.heading == "Load Unsubscribe Pages?")
        #expect(consent.verb == "Load Pages")
        #expect(consent.lines.first?.name == "https://lists.example/leave", "the address is shown as text")
        await conversation.answerUnsubscribe(true)
        let press = try #require(conversation.unsubscribing)
        #expect(press.verb == "Unsubscribe")
        #expect(press.lines.first?.text.hasPrefix("press “Unsubscribe”") == true)
        #expect(said.isEmpty, "nothing is pressed before the second yes")
        await conversation.answerUnsubscribe(true)
        #expect(conversation.unsubscribing == nil)
        #expect(said == ["Unsubscribed from Linden Books"])
    }

    @Test func theSheetStaysUpWithItsButtonsOffWhileRustReadsThePage() async throws {
        let (model, mail) = try await shown("20% off travel guides this weekend")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var release: CheckedContinuation<Void, Never>?
        var asked = 0
        conversation.leaver = { _, _ in
            asked += 1
            await withCheckedContinuation { release = $0 }
            return .said(line: "")
        }
        conversation.unsubscribing = UnsubscribeQuestion(
            heading: "Load Unsubscribe Pages?", body: nil, lines: [], verb: "Load Pages", reads: true)
        let answering = Task { await conversation.answerUnsubscribe(true) }
        try await until("the answer to wait") { release != nil }
        #expect(conversation.unsubscribing != nil, "the sheet stays while Rust works")
        #expect(conversation.unsubscribeWorking)
        await conversation.answerUnsubscribe(true)
        #expect(asked == 1, "a second yes while Rust works asks nothing")
        release?.resume()
        await answering.value
        #expect(conversation.unsubscribing == nil)
        #expect(!conversation.unsubscribeWorking)
    }

    @Test func leavingTheConversationEndsTheSheetsWork() async throws {
        let (model, mail) = try await shown("20% off travel guides this weekend")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var release: CheckedContinuation<Void, Never>?
        conversation.leaver = { _, _ in
            await withCheckedContinuation { release = $0 }
            return .said(line: "")
        }
        conversation.unsubscribing = UnsubscribeQuestion(heading: "", body: nil, lines: [], verb: "")
        let answering = Task { await conversation.answerUnsubscribe(true) }
        try await until("the answer to wait") { release != nil }
        conversation.leave()
        #expect(conversation.unsubscribing == nil && !conversation.unsubscribeWorking)
        release?.resume()
        await answering.value
    }

    @Test func blockSenderAsksFirst() async throws {
        let (model, mail) = try await shown("20% off travel guides this weekend")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var acts: [ActOutcome] = []
        conversation.acted = { acts.append($0) }
        await conversation.blockSender()
        let question = try #require(conversation.blocking)
        #expect(question.heading == "Block Linden Books?")
        #expect(acts.isEmpty, "nothing goes before the person says yes")
        // No answers the question and blocks nothing.
        await conversation.answerBlock(false)
        #expect(conversation.blocking == nil && acts.isEmpty)
        await conversation.blockSender()
        await conversation.answerBlock(true)
        #expect(acts.count == 1)
        #expect(acts.first?.toast == "Blocked offers@lindenbooks.example", "\(acts)")
        #expect(acts.first?.undo != nil)
    }

    @Test func aClosedConversationDropsTheUnsubscribeStep() async throws {
        let (model, mail) = try await shown("20% off travel guides this weekend")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var release: CheckedContinuation<Void, Never>?
        conversation.leaver = { _, _ in
            await withCheckedContinuation { release = $0 }
            return .openPage(url: "https://lists.example/leave")
        }
        var opened: [URL] = []
        var said: [String] = []
        conversation.openLink = { opened.append($0) }
        conversation.say = { said.append($0) }
        let asking = Task { await conversation.answerUnsubscribe(true) }
        try await until("the answer to wait") { release != nil }
        conversation.leave()
        release?.resume()
        await asking.value
        #expect(opened.isEmpty, "a page for a conversation that left")
        #expect(said.isEmpty)
    }

    @Test func theListBandAndItsSheetRenderForALook() async throws {
        let line = UnsubscribeLineData(
            name: "Trail Notes", text: "send this request from h…@me.example",
            request: RequestData(
                to: "To: leave@trailnotes.example", subject: "Subject: unsubscribe", body: ""))
        let question = UnsubscribeQuestion(
            heading: "Unsubscribe from Trail Notes?", body: nil, lines: [line], verb: "Unsubscribe")
        let sheet = UnsubscribeSheet(question: question) { _ in }.frame(width: 440)
        let band = ListBand(unsubscribe: {}, hide: {}).frame(width: 640)
        let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] ?? NSTemporaryDirectory()
        func write(_ picture: NSImage?, _ name: String) throws {
            let tiff = try #require(picture?.tiffRepresentation)
            let png = try #require(NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]))
            try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent(name))
        }
        let sheetRenderer = ImageRenderer(content: sheet)
        sheetRenderer.scale = 2
        try write(sheetRenderer.nsImage, "unsubscribe-sheet.png")
        let bandRenderer = ImageRenderer(content: band)
        bandRenderer.scale = 2
        try write(bandRenderer.nsImage, "list-band.png")
    }

    @Test func createRuleOpensTheSheetPrefilled() async throws {
        let (model, mail) = try await shown("20% off travel guides this weekend")
        defer { model.stop(); mail.close() }
        var asked: [(Int64, ThreadKey)] = []
        model.showRuleFrom = { asked.append(($0, $1)) }
        await model.createRule()
        let (account, message) = try #require(asked.first)
        let rules = try #require(await RulesModel.open(mail: mail, account: account))
        defer { rules.close() }
        await rules.openForm(from: message)
        let draft = try #require(rules.form)
        let source = try #require(draft.words.source)
        #expect(source.sender == "offers@lindenbooks.example")
        #expect(draft.senderMode == 1 && draft.from == "offers@lindenbooks.example")
        draft.senderMode = 2
        #expect(draft.from == "lindenbooks.example")
        draft.recipient = 1
        #expect(draft.to == source.recipients[0])
        draft.useSubject = true
        #expect(draft.subject == source.subject)
        draft.useSubject = false
        #expect(draft.subject.isEmpty)
    }

    @Test func createRuleWithTwoRowsSaysWhyNot() async throws {
        let (model, mail) = try await shown("20% off travel guides this weekend")
        defer { model.stop(); mail.close() }
        var opened = false
        model.showRuleFrom = { _, _ in opened = true }
        model.ruleFinder = { _ in .refused(line: "Select one message to create a rule") }
        await model.createRule()
        #expect(!opened)
        #expect(model.toast == "Select one message to create a rule")
    }
}

