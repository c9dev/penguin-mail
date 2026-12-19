import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import AppKit
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// A message read from a file, in a window of its own, on the demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct LooseWindowTests {
    static let kites = Data(
        ("From: Carl <carl@example.com>\r\nTo: me@example.com\r\nSubject: Kite plans\r\n"
            + "Date: Mon, 19 Oct 2026 08:12:00 +0000\r\nMessage-ID: <kites@example.com>\r\n"
            + "Content-Type: text/plain\r\n\r\nWe fly at dawn on the ridge.\r\n").utf8)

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

    func file(_ mail: PenguinMail, named name: String = "kites.eml", _ bytes: Data = kites) async throws
        -> LooseFileData
    {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let url = folder.appendingPathComponent(name)
        try bytes.write(to: url)
        return try await mail.readMailFile(path: url.path)
    }

    @Test func anEmlFileOpensAReadingWindowModel() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = LooseModel(mail: mail, file: try await file(mail))
        defer { model.stop() }
        model.start()
        try await until("the page and the title") {
            model.conversation.page != nil && model.conversation.looseTitle != nil
        }
        #expect(model.conversation.page?.html.contains("We fly at dawn on the ridge.") == true)
        // The title is the subject over the file's name.
        #expect(model.title == "Kite plans")
        #expect(model.subtitle == "kites.eml")
        #expect(model.answerable)
        #expect(model.conversation.isLoose)
    }

    @Test func theTitleIsMessageUntilTheSubjectIsRead() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = LooseModel(mail: mail, file: try await file(mail))
        defer { model.stop() }
        #expect(model.title == "Message")
        #expect(model.subtitle == "")
    }

    @Test func replyMakesADraftFromTheLooseMessage() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = LooseModel(mail: mail, file: try await file(mail))
        defer { model.stop() }
        var draft: DraftData?
        model.compose = { draft = $0 }
        model.start()
        try await until("the title") { model.conversation.looseTitle != nil }
        await model.menuRun(.reply)
        #expect(draft?.subject == "Re: Kite plans")
        #expect(draft?.to == ["Carl <carl@example.com>"])
    }

    @Test func theMenuLeavesTheMailboxCommandsOff() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = LooseModel(mail: mail, file: try await file(mail))
        defer { model.stop() }
        for id in [CommandId.reply, .replyAll, .forward, .print, .export, .viewSource] {
            #expect(model.menuIsOn(id), "\(id) acts on the message itself")
        }
        for id in [CommandId.archive, .trash, .junk, .toggleFlag, .unsubscribe, .blockSender] {
            #expect(!model.menuIsOn(id), "\(id) acts on a mailbox")
        }
    }

    @Test func closingTheWindowBeforeItOpensLetsRustForgetTheMessage() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let held = try await file(mail)
        let model = LooseModel(mail: mail, file: held)
        model.stop()
        // Rust no longer has it: a conversation that asks for it fails.
        let handle = mail.openThread(sink: NullSink(), theme: .light)
        await #expect(throws: FfiError.self) { try await handle.showLoose(id: held.id) }
    }

    @Test func closingTheWindowBeforeTheMessageArrivesDropsTheAnswer() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = LooseModel(mail: mail, file: try await file(mail))
        model.start()
        model.stop()
        try await Task.sleep(for: .milliseconds(300))
        #expect(model.conversation.page == nil)
        #expect(model.conversation.key == nil)
    }

    @Test func theProblemWindowRendersItsReason() throws {
        let view = FileProblemView(name: "notes.eml", reason: "This file does not hold a message.")
        for dark in [false, true] {
            let size = CGSize(width: 520, height: 300)
            let host = NSHostingView(
                rootView: view.frame(width: size.width, height: size.height)
                    .background(Color(nsColor: .windowBackgroundColor)))
            let window = NSWindow(
                contentRect: CGRect(origin: .zero, size: size), styleMask: [.titled],
                backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = host
            host.frame = CGRect(origin: .zero, size: size)
            host.layoutSubtreeIfNeeded()
            host.displayIfNeeded()
            let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: bitmap)
            if let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] {
                let png = try #require(bitmap.representation(using: .png, properties: [:]))
                try png.write(
                    to: URL(fileURLWithPath: folder).appendingPathComponent(
                        "problem-\(dark ? "dark" : "light").png"))
            }
        }
    }
}

/// A conversation sink that hears nothing.
private final class NullSink: ThreadSink, @unchecked Sendable {
    func whole(html: String, baseUrl: String, imagesAllowed: Bool) {}
    func patch(articles: [ArticlePatch]) {}
    func attachments(items: [AttachmentRow]) {}
    func offerImages(offer: ImageOffer?) {}
    func toast(text: String) {}
    func offerRemember(offer: RememberData?) {}
    func invitation(card: InvitationCardData?) {}
    func seal(seal: SealData?) {}
    func translation(card: TranslationCardData?) {}
    func listBand(offered: Bool) {}
    func cleared() {}
}
