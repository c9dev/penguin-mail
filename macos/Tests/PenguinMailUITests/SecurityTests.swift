import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Sign, Encrypt and the read receipt in the composer. Rust answers what is
/// offered; these tests put the answers in by hand.
@Suite(.serialized, .takesTurns) @MainActor
struct SecurityTests {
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
        var draft = try await mail.blank(account: nil)
        draft.html = "<p>Hello</p>"
        let model = ComposeModel(mail: mail, draft: draft)
        model.autosaveDelay = .seconds(600)
        model.keyPause = .milliseconds(30)
        return (mail, model)
    }

    static func offered(
        can: Bool = true, encrypt: Bool = false, sign: Bool = false, note: String = "",
        said: String? = nil
    ) -> ProtectionData {
        ProtectionData(
            offered: true, sign: sign, canEncrypt: can, encrypt: encrypt, note: note,
            shield: said.map { ProtectionShield(icon: "security-high-symbolic", said: $0) })
    }

    @Test func theMenuHasNoSignOrEncryptWithoutAnEngine() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        model.protector = { _, _ in
            ProtectionData(
                offered: false, sign: false, canEncrypt: false, encrypt: false, note: "", shield: nil)
        }
        await model.askKeys()
        #expect(model.protection?.offered == false)
        #expect(model.protection?.shield == nil)
        #expect(SecurityMenu.symbol(for: nil) == "lock")
    }

    @Test func encryptIsDisabledWithItsReason() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        let reason = "gpg holds no key for bob@example.com."
        model.protector = { _, choosing in
            // Choosing Encrypt with no key turns nothing on.
            Self.offered(can: false, encrypt: false, note: reason)
        }
        await model.askKeys()
        #expect(model.protection?.canEncrypt == false)
        #expect(model.protection?.note == reason)
        await model.chooseEncrypt(true)
        #expect(!model.encrypt)
        #expect(!model.draftData().encrypt)
    }

    @Test func theShieldNamesWhatGoesOut() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        model.protector = { draft, choosing in
            Self.offered(
                encrypt: choosing ?? draft.encrypt, sign: draft.sign,
                said: draft.sign ? "Signed" : nil)
        }
        await model.chooseSign(true)
        #expect(model.protection?.shield?.said == "Signed")
        #expect(model.draftData().sign)
        #expect(SecurityMenu.symbol(for: model.protection?.shield) == "checkmark.seal.fill")
        await model.chooseEncrypt(true)
        #expect(model.encrypt && model.draftData().encrypt)
        await model.chooseSign(false)
        #expect(model.protection?.shield == nil)
    }

    @Test func typingRecipientsAsksTheKeysOnceAfterAPause() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        var asked = 0
        model.protector = { _, _ in
            asked += 1
            return Self.offered()
        }
        model.to.typing = "a"
        model.to.typing = "ann@example.org"
        model.to.commit()
        model.cc.typing = "bob@example.org"
        model.cc.commit()
        try await until("the first question") { asked > 0 }
        try await Task.sleep(for: .milliseconds(200))
        #expect(asked == 1, "two changes close together ask once")
        model.cc.typing = "cy@example.org"
        model.cc.commit()
        try await until("the second question") { asked == 2 }
    }

    @Test func aKeyAnswerAfterTheComposerClosedChangesNothing() async throws {
        let (mail, model) = try await opened()
        defer { mail.close() }
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.protector = { _, _ in
            for await _ in gate { break }
            return Self.offered(encrypt: true, said: "Encrypted")
        }
        let asking = Task { await model.askKeys() }
        await Task.yield()
        model.stop()
        release.yield()
        await asking.value
        #expect(model.protection == nil, "a closed window takes no answer")
        #expect(!model.encrypt)
    }

    @Test func anEarlierQuestionsAnswerDoesNotWriteOverALaterOne() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        let (gate, release) = AsyncStream<Void>.makeStream()
        var calls = 0
        model.protector = { _, _ in
            calls += 1
            if calls == 1 {
                for await _ in gate { break }
                return Self.offered(note: "old")
            }
            return Self.offered(note: "new")
        }
        let first = Task { await model.askKeys() }
        await Task.yield()
        await model.askKeys()
        #expect(model.protection?.note == "new")
        release.yield()
        await first.value
        #expect(model.protection?.note == "new")
    }

    @Test func theReceiptToggleReachesTheSendCall() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        model.to.typing = "ann@example.org"
        model.to.commit()
        model.setReceipt(true)
        model.subject = "Receipt"
        var sent: DraftData?
        model.sender = { draft, _, _ in
            sent = draft
            return .handed
        }
        await model.send()
        #expect(sent?.receipt == true)
        #expect(model.draftData().receipt)
    }

    @Test func sendAsPlainTextReachesTheSendCallFromTheFormatMenu() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        model.to.typing = "ann@example.org"
        model.to.commit()
        #expect(!model.isOn(.sendAsPlainText), "off unless asked for")
        #expect(model.canRun(.sendAsPlainText))
        model.run(.sendAsPlainText)
        #expect(model.isOn(.sendAsPlainText))
        model.subject = "Plain"
        var sent: DraftData?
        model.sender = { draft, _, _ in
            sent = draft
            return .handed
        }
        await model.send()
        #expect(sent?.plainOnly == true)
    }
}
