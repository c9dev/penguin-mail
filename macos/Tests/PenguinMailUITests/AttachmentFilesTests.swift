import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Quick Look on a scratch copy, and Save All, on the demo's lake photos.
@Suite(.serialized, .takesTurns) @MainActor
struct AttachmentFilesTests {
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

    /// The main window on the lake photos' thread, with its two files.
    func lake() async throws -> (MainModel, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        await model.start()
        try await until("rows") { model.sidebar != nil && model.rows.count >= 3 }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox") { model.listState == .loaded && !model.rows.isEmpty }
        let row = try #require(model.rows.first { $0.subject == "Photos from the lake" })
        model.select(thread: row.key)
        try await until("the files") { model.conversation.attachments.count == 2 }
        return (model, mail)
    }

    @Test func anAttachedMessageOpensInAWindowOfItsOwn() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        try await until("rows") { model.sidebar != nil && model.rows.count >= 3 }
        model.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox") { model.listState == .loaded && !model.rows.isEmpty }
        let row = try #require(model.rows.first { $0.subject == "Fwd: Cabin booking confirmed" })
        model.select(thread: row.key)
        try await until("the file") { !model.conversation.attachments.isEmpty }
        let conversation = model.conversation
        var opened: LooseFileData?
        var quickLooked = false
        conversation.openMessage = { opened = $0 }
        conversation.quickLook = { _, _ in quickLooked = true }
        await conversation.preview(conversation.attachments[0])
        #expect(opened != nil, "the message gets a window")
        #expect(!quickLooked, "and no Quick Look")
        #expect(opened?.answerable == true)
    }

    @Test func aPreviewLinkAsksRustForAFile() async throws {
        let (model, mail) = try await lake()
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var shown: URL?
        var closed: (@MainActor () -> Void)?
        conversation.quickLook = { url, done in
            shown = url
            closed = done
        }
        await conversation.preview(conversation.attachments[0])
        let url = try #require(shown)
        #expect(url.lastPathComponent == "dock-sunrise.jpg")
        #expect(FileManager.default.fileExists(atPath: url.path))
        // The copy is private to the person.
        let mode = try FileManager.default.attributesOfItem(atPath: url.path)[.posixPermissions] as? Int
        #expect(mode == 0o600)
        // Another program may open it, so it is marked as mail's too.
        let marked = try url.resourceValues(forKeys: [.quarantinePropertiesKey]).quarantineProperties
        #expect(marked?["LSQuarantineType"] as? String == "LSQuarantineTypeEmailAttachment")
        // Quick Look closing gives it back, and Rust deletes it.
        let finish = try #require(closed)
        finish()
        try await until("the copy to go") { !FileManager.default.fileExists(atPath: url.path) }
    }

    /// Quick Look would load the page the file names.
    @Test func aLinkFileIsSavedAndNeverShownInQuickLook() async throws {
        let (model, mail) = try await lake()
        defer { model.stop(); mail.close() }
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("penguin-link-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let conversation = model.conversation
        var shown: [String] = []
        var asked = 0
        conversation.quickLook = { url, _ in shown.append(url.lastPathComponent) }
        conversation.chooseFile = { _ in
            asked += 1
            return nil
        }
        for name in ["trip.webloc", "trip.inetloc", "trip.url", "trip.svg"] {
            let file = folder.appendingPathComponent(name)
            try Data("x".utf8).write(to: file)
            conversation.previewer = { _, _ in .file(path: file.path) }
            await conversation.preview(conversation.attachments[0])
        }
        #expect(shown == ["trip.svg"])
        #expect(asked == 3, "the others are offered to save")
    }

    @Test func saveAllSaysRustsLine() async throws {
        let (model, mail) = try await lake()
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("penguin-save-all-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        var said: [String] = []
        conversation.say = { said.append($0) }
        conversation.chooseFolder = { folder }
        let message = conversation.attachments[0].messageId
        await conversation.saveAll(message: message)
        #expect(said.last == "Saved 2 attachments to \(folder.lastPathComponent)", "\(said)")
        let names = try FileManager.default.contentsOfDirectory(atPath: folder.path).sorted()
        #expect(names == ["dock-sunrise.jpg", "ridge.jpg"])
        // Each file is marked as one that came by mail.
        let marked = try URL(fileURLWithPath: folder.appendingPathComponent("ridge.jpg").path)
            .resourceValues(forKeys: [.quarantinePropertiesKey]).quarantineProperties
        #expect(marked?["LSQuarantineType"] as? String == "LSQuarantineTypeEmailAttachment")
        // A person who backs out of the panel saves nothing.
        conversation.chooseFolder = { nil }
        said.removeAll()
        await conversation.saveAll(message: message)
        #expect(said.isEmpty)
    }

    @Test func aClosedConversationDropsAPreview() async throws {
        let (model, mail) = try await lake()
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var shown = 0
        var said: [String] = []
        conversation.quickLook = { _, _ in shown += 1 }
        conversation.say = { said.append($0) }
        // Rust's answer waits until the test lets it go.
        var release: CheckedContinuation<Void, Never>?
        var held: PreviewData?
        conversation.previewer = { handle, id in
            let answer = try await handle.previewAttachment(id: id)
            held = answer
            await withCheckedContinuation { release = $0 }
            return answer
        }
        let asking = Task { await conversation.preview(conversation.attachments[0]) }
        try await until("the answer to wait") { release != nil }
        // The person leaves the conversation, and then the answer comes.
        conversation.leave()
        release?.resume()
        await asking.value
        #expect(shown == 0, "Quick Look opened for a conversation that left")
        #expect(said.isEmpty)
        // The copy was given back: the file is gone.
        if case .file(let path) = held {
            try await until("the copy to go") { !FileManager.default.fileExists(atPath: path) }
        } else {
            Issue.record("Rust gave no file: \(String(describing: held))")
        }
    }
}
