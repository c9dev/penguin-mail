import AppKit
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// A sheet given less height than what it holds centers it, so its first
/// line and its buttons go past the edges.
@Suite(.serialized, .takesTurns) @MainActor
struct SheetFitTests {
    /// How high `view` is drawn in a space of `size`.
    func drawn<V: View>(_ view: V, in size: CGSize) -> CGFloat {
        NSHostingController(rootView: view).sizeThatFits(in: size).height
    }

    @Test func theDetectorSeesWhatIsCutOff() {
        let tall = VStack { Text("Top"); Color.clear.frame(width: 50, height: 160); Button("Bottom") {} }
        let cut = spill(tall, size: CGSize(width: 100, height: 120))
        #expect(cut.top > 10 && cut.bottom > 10, "\(cut)")
        let whole = spill(tall, size: CGSize(width: 100, height: 260))
        #expect(max(whole.top, whole.bottom, whole.left, whole.right) == 0, "\(whole)")
    }

    @Test func theWritingReviewKeepsItsButtonsInAnySheet() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        let review = WritingReviewModel(
            item: WritingItem(key: "reply", label: "Suggest a Reply", request: "Suggest a reply."),
            review: WritingReview(
                disclosure: """
                    The message goes to 192.0.2.3, for a model to read.
                    Review the suggestion before applying it. It replaces the selected text, or the \
                    body above the signature. Formatting in that part is replaced. Only Suggest a \
                    Reply can read the conversation and its attachments.
                    """,
                generating: "", ready: "Review and edit the suggestion, then apply it to the draft.",
                nothing: ""),
            held: NSRange(), heldText: "", revision: 0)
        review.status = review.words.ready
        let page = WritingSheet(model: model, review: review).page
        // The sheet is 520 high over a small composer and grows with it.
        for height in stride(from: CGFloat(520), through: 700, by: 20) {
            let takes = drawn(page, in: CGSize(width: 560, height: height))
            #expect(takes <= height, "a sheet of \(height) pt draws \(takes) pt")
        }
        try AccountPagesRenderTests().render(
            WritingSheet(model: model, review: review), named: "writing-sheet",
            size: CGSize(width: 560, height: 520))
    }

    @Test func theProvidersFitTheAccountSheetAndTheFirstRun() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let setup = AccountSetup(mail: mail)
        defer { setup.close() }
        await setup.start(.pick)
        guard case .pick(let pick) = setup.page else {
            Issue.record("the first page: \(setup.page)")
            return
        }
        // Everything shows without scrolling, under the row with Cancel.
        let size = AddAccountSheet.size
        let sheet = drawn(AddAccountSheet(setup: setup).page, in: size)
        #expect(sheet <= size.height, "a sheet of \(size.height) pt draws \(sheet) pt")
        let picker = PickView(page: pick, tile: { _ in }, byHand: { _ in })
        let choices = drawn(picker.choices, in: size)
        #expect(choices + 40 <= size.height, "the choices take \(choices) pt")
        // The first-run window shows the same page and can be 480 high.
        let small = CGSize(width: size.width, height: 440)
        let welcome = drawn(picker, in: small)
        #expect(welcome <= small.height, "the welcome draws \(welcome) pt in \(small.height)")
    }

    /// A sheet or a popover as tall as it gets fits a small screen, and at
    /// every height it can take nothing goes past its edges.
    func fits<V: View>(_ view: V, _ name: String) {
        let control = NSHostingController(rootView: view)
        let full = control.sizeThatFits(in: CGSize(width: 10_000, height: 10_000))
        let least = control.sizeThatFits(in: CGSize(width: full.width, height: 0)).height
        #expect(full.height <= 640, "\(name) grows to \(full.height) pt")
        for height in stride(from: least, through: max(least, min(full.height, 640)), by: 40) {
            let cut = spill(view, size: CGSize(width: full.width, height: height))
            #expect(
                max(cut.top, cut.left, cut.bottom, cut.right) <= 1,
                "\(name) at \(height) pt is cut off: \(cut)")
        }
    }

    @Test func theListsThatGrowScroll() async throws {
        let long = String(repeating: "Please take this address off the list. ", count: 20)
        let lines = (0..<12).map { at in
            UnsubscribeLineData(
                name: "List \(at)", text: "Sends a request to leave.",
                request: RequestData(to: "To: leave@list.example", subject: "Subject: leave", body: long))
        }
        for shown in [lines, Array(lines.prefix(1))] {
            fits(
                UnsubscribeSheet(
                    question: UnsubscribeQuestion(
                        heading: "Unsubscribe?", body: "Each list is asked by itself.", lines: shown,
                        verb: "Unsubscribe")
                ) { _ in }.frame(width: 420), "Unsubscribe, \(shown.count) lists")
        }
        let leg = PassLegData(
            name: "BA 117, LHR → JFK", width: 5, modules: (0..<25).map { $0 % 2 == 0 }, label: "code")
        for count in [1, 4] {
            let legs = Array(repeating: leg, count: count)
            fits(PassSheet(pass: PassSheetData(legs: legs, quiet: 4)) {}, "Boarding Pass, \(count) codes")
        }
    }

    @Test func aBusyDaysPopoversScroll() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = CalendarModel(mail: mail)
        defer { model.close(); mail.close() }
        await model.open()
        let limit = ContinuousClock.now + .seconds(60)
        while model.page?.timed.contains(where: { $0.block.title == "Quarterly review" }) != true {
            if ContinuousClock.now > limit { Issue.record("no week"); return }
            try await Task.sleep(for: .milliseconds(10))
        }
        let block = try #require(model.page?.timed.first { $0.block.title == "Quarterly review" }?.block)
        let row = AgendaRowData(block: block, when: "10:00", subtitle: "Work")
        let card = MoreCardData(
            column: 0, lane: 0, top: 0, bottom: 1, allDay: false, endColumn: 0, label: "30 more",
            spoken: "30 more", spots: [])
        for count in [2, 30] {
            fits(
                MoreEventsView(more: MoreEvents(card: card, rows: Array(repeating: row, count: count))) { _ in },
                "\(count) more")
        }
        await model.show(block.spot)
        var details = try #require(model.popover).details
        details.guests = Array(repeating: try #require(details.guests.first), count: 80)
        let popover = EventPopover(details: details, calendar: model)
        popover.showAllGuests = true
        fits(EventPopoverView(model: popover).fixedSize(), "80 guests")
    }

    @Test func theWindowsHoldWhatTheyShowAtTheirSmallest() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        func holds<V: View>(_ view: V, _ width: CGFloat, _ height: CGFloat, _ name: String) {
            // What a window at its smallest gives its content: the size
            // asked for, or more when the content says it needs it.
            let asked = view.frame(minWidth: width, minHeight: height)
            let least = NSHostingController(rootView: asked).sizeThatFits(in: .zero)
            let cut = spill(view, size: least)
            #expect(
                max(cut.top, cut.left, cut.bottom, cut.right) <= 1,
                "\(name) at \(least) is cut off: \(cut)")
            #expect(least.width <= 900 && least.height <= 640, "\(name) needs \(least)")
        }
        holds(Welcome(mail: mail) { _ in }, 720, 480, "the first run")
        await model.start()
        for space in [SpaceKind.mail, .calendar, .contacts, .tasks] {
            await model.spaces.show(space)
            try await Task.sleep(for: .milliseconds(500))
            holds(MainView(model: model), 720, 480, "the main window in \(space)")
        }
        holds(AssistantPane(model: model.assistant), 360, 420, "the assistant")
        let draft = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        let least = ComposeView.least
        holds(ComposeView(model: draft), least.width, least.height, "the composer")
    }
}
