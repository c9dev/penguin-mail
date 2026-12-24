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
}
