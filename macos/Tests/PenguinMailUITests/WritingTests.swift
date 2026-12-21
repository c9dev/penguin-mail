import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Write with AI in the composer: what a review holds and what applying a
/// suggestion does to the body, against a demo core on its own thread. The
/// model call itself is tested in ffi against a model on a loopback port.
@Suite(.serialized, .takesTurns) @MainActor
struct WritingTests {
    func composer(_ mail: PenguinMail, _ text: String) async throws -> ComposeModel {
        let compose = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        compose.body.select(NSRange(location: 0, length: 0))
        compose.body.insertText(text)
        return compose
    }

    func review(_ compose: ComposeModel, held: NSRange, suggestion: String) -> WritingReviewModel {
        let text = (compose.body.storage.string as NSString).substring(with: held)
        let review = WritingReviewModel(
            item: WritingItem(key: "improve", label: "Improve Writing…", request: "Improve it."),
            review: WritingReview(disclosure: "", generating: "", ready: "", nothing: ""),
            held: held, heldText: text, revision: compose.editCount)
        review.suggestion = suggestion
        compose.writingReview = review
        return review
    }

    @Test func applyingReplacesTheHeldWordsAndKeepsTheRest() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await composer(mail, "see you thursday\n\nKeep this.")
        let held = NSRange(location: 0, length: ("see you thursday\n\n" as NSString).length)
        let shown = review(compose, held: held, suggestion: "See you on Thursday.\n")
        #expect(compose.applyWriting(shown) == nil)
        #expect(compose.body.storage.string.hasPrefix("See you on Thursday.\n\nKeep this."))
        #expect(compose.writingReview == nil, "the review closes")
    }

    @Test func aDraftChangedMeanwhileRefusesTheSuggestion() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await composer(mail, "first words")
        let shown = review(compose, held: NSRange(location: 0, length: 11), suggestion: "Other words")
        compose.body.insertText(" and more")
        #expect(compose.applyWriting(shown) != nil, "Rust's reason why not")
        #expect(compose.body.storage.string.hasPrefix("first words and more"))
        #expect(compose.writingReview === shown, "the review stays to be closed")
    }

    @Test func anEmptySuggestionIsNotApplied() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = try await composer(mail, "words")
        let shown = review(compose, held: NSRange(location: 0, length: 5), suggestion: "  \n")
        #expect(!shown.canApply)
        #expect(compose.applyWriting(shown) != nil)
        #expect(compose.body.storage.string.hasPrefix("words"))
    }

    @Test func theMenuHidesWhileNoModelIsSetUp() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let compose = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        await compose.readWritingMenu()
        #expect(compose.writingMenu?.offered == false)
    }
}
