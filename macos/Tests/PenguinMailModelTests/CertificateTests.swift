import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// The review of a server certificate the system refused. A question
/// that was never answered counts as Cancel.
@Suite(.serialized, .takesTurns) @MainActor
struct CertificateTests {
    let review = CertificateReview(
        pin: "ab12",
        heading: "Trust this server?", body: "It signed its own certificate.",
        rows: [
            CertificateRow(label: "Issued by", value: "imap.example.com", fingerprint: false),
            CertificateRow(label: "Fingerprint (SHA-256)", value: "AB CD EF", fingerprint: true),
        ])

    @Test func aClosedReviewCountsAsCancel() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let setup = AccountSetup(mail: mail)
        await setup.start(.tile(.other))
        setup.certificateAsked(1, review)
        let question = try #require(setup.certificate)
        #expect(question.result == nil, "the question waits for the person")
        setup.close()
        #expect(question.result == false, "closing the sheet cancels it")
        #expect(setup.certificate == nil)
    }

    @Test func theAnswerGoesToTheCoreOnceAndOnlyOnce() async throws {
        var answers: [Bool] = []
        let question = CertificateQuestion(review: review) { answers.append($0) }
        question.accept()
        question.cancel()
        question.accept()
        #expect(answers == [true], "a second press changes nothing")
        #expect(question.result == true)
    }

    @Test func aWaitingAccountWithNothingNotedIsPoked() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let main = MainModel(mail: mail)
        await main.start()
        defer { main.stop() }
        let account = try #require(main.accounts.first).id
        await main.reviewCertificate(account: account)
        #expect(main.certificate == nil, "nothing is noted: the account connects again instead")
    }
}
