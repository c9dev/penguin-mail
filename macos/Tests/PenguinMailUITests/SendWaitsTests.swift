import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// What Send waits for before the message goes: files being read, and the
/// address the writer asked for.
@Suite(.serialized, .takesTurns) @MainActor
struct SendWaitsTests {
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

    struct Unreadable: LocalizedError {
        var errorDescription: String? { "the disk is gone" }
    }

    /// A message ready to go, and the drafts that went.
    final class Sent { var drafts: [DraftData] = [] }

    func ready() async throws -> (PenguinMail, ComposeModel, Sent) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        model.autosaveDelay = .seconds(600)
        model.to.typing = "ann@example.org"
        model.subject = "Plan"
        model.body.insertText("Words")
        let sent = Sent()
        model.sender = { draft, _, _ in
            sent.drafts.append(draft)
            return .handed
        }
        return (mail, model, sent)
    }

    @Test func sendWaitsForAFileStillBeingRead() async throws {
        let (mail, model, sent) = try await ready()
        defer { model.stop(); mail.close() }
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.fileReader = { url in
            if url.lastPathComponent == "slow.pdf" { for await _ in gate { break } }
            return Data("bytes".utf8)
        }
        let files = ["quick.txt", "slow.pdf"].map { URL(fileURLWithPath: "/nowhere/\($0)") }
        let reading = Task { await model.attach(files) }
        try await until("the first file") { model.attachments.count == 1 }
        #expect(model.reading.map(\.name) == ["slow.pdf"], "it shows while it is read")
        let sending = Task { await model.send() }
        try await until("the wait") { model.sendQueued }
        #expect(sent.drafts.isEmpty)
        release.yield()
        await reading.value
        await sending.value
        #expect(sent.drafts.first?.attachments.map(\.filename) == ["quick.txt", "slow.pdf"])
        #expect(!model.sendQueued)
    }

    @Test func aFileThatCannotBeReadIsNamedAndKeepsTheMessageHere() async throws {
        let (mail, model, sent) = try await ready()
        defer { model.stop(); mail.close() }
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.fileReader = { url in
            guard url.lastPathComponent == "lost.pdf" else { return Data("bytes".utf8) }
            for await _ in gate { break }
            throw Unreadable()
        }
        let files = ["lost.pdf", "good.txt"].map { URL(fileURLWithPath: "/nowhere/\($0)") }
        let reading = Task { await model.attach(files) }
        try await until("the read") { model.reading.count == 2 }
        let sending = Task { await model.send() }
        try await until("the wait") { model.sendQueued }
        release.yield()
        await reading.value
        await sending.value
        #expect(sent.drafts.isEmpty, "a message never goes without a file the writer attached")
        #expect(model.phase == .editing)
        #expect(model.notice == "Could not read lost.pdf: the disk is gone", "the good file does not hide it")
        #expect(model.attachments.map(\.filename) == ["good.txt"])
        // Pressed again, it goes as it stands.
        await model.send()
        #expect(sent.drafts.count == 1)
    }

    @Test func sendWaitsForAMaskedAddressStillBeingMade() async throws {
        let (mail, model, sent) = try await ready()
        defer { model.stop(); mail.close() }
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.addressMaker = { draft, _ in
            for await _ in gate { break }
            var moved = draft
            moved.from = "masked@hide.example"
            return moved
        }
        let making = Task { await model.makeMaskedAddress() }
        await Task.yield()
        let sending = Task { await model.send() }
        try await until("the wait") { model.sendQueued }
        #expect(sent.drafts.isEmpty, "not from the address the writer is hiding")
        release.yield()
        await making.value
        await sending.value
        #expect(sent.drafts.map(\.from) == ["masked@hide.example"])
    }

    @Test func anAddressThatCouldNotBeMadeKeepsTheMessageHere() async throws {
        let (mail, model, sent) = try await ready()
        defer { model.stop(); mail.close() }
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.addressMaker = { _, _ in
            for await _ in gate { break }
            throw FfiError.Failed(reason: "Could not make a masked address: offline")
        }
        let making = Task { await model.makeMaskedAddress() }
        await Task.yield()
        let sending = Task { await model.send() }
        try await until("the wait") { model.sendQueued }
        release.yield()
        await making.value
        await sending.value
        #expect(sent.drafts.isEmpty)
        #expect(model.notice == "Could not make a masked address: offline")
    }

    @Test func aSuffixTypedAndNotCommittedIsWhereTheMessageGoesFrom() async throws {
        let (mail, model, sent) = try await ready()
        defer { model.stop(); mail.close() }
        let base = model.from
        model.fromRow = FromRowData(
            base: base, suffix: "", suffixes: true, masks: false, masked: false, shown: base)
        var asked: [String?] = []
        model.addressMaker = { draft, suffix in
            asked.append(suffix)
            if suffix == "nope" { throw FfiError.Failed(reason: "Enter a permitted suffix.") }
            var moved = draft
            moved.from = "me+shop@fernwood.example"
            return moved
        }
        model.typedSuffix = "nope"
        await model.send()
        #expect(sent.drafts.isEmpty, "a suffix the address does not allow stops it")
        #expect(model.notice == "Enter a permitted suffix.")
        model.typedSuffix = "+shop"
        await model.send()
        #expect(asked == ["nope", "+shop"])
        #expect(sent.drafts.map(\.from) == ["me+shop@fernwood.example"])
    }

    @Test func aReplyToAnotherAddressSaysWhereItGoes() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        var draft = try await mail.blank(account: nil)
        draft.to = ["customer@elsewhere.example"]
        draft.redirected = RedirectData(address: "customer@elsewhere.example", sender: "Shop")
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop(); mail.close() }
        #expect(
            model.redirectLine
                == "Replies to this message go to customer@elsewhere.example, not to Shop.")
        model.to.remove(at: 0)
        #expect(model.redirectLine == nil)
    }
}
