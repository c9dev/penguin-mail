import AppKit
import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing
import WebKit

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Remembering a sender's pictures, the message source, saving mail and the
/// text size, on the demo's threads.
@Suite(.serialized, .takesTurns) @MainActor
struct ReadingTests {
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

    /// The main window on the thread whose subject is `subject`.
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

    @Test func theRememberOfferAppearsAfterAOneTimeLoad() async throws {
        let (model, mail) = try await shown("Your September statement is ready")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        try await until("the offer to load") { conversation.imageOffer != nil }
        #expect(conversation.remember == nil)
        await conversation.loadImages()
        try await until("the offer to remember") { conversation.remember != nil }
        let offer = try #require(conversation.remember)
        #expect(offer.line == "Always load images from statements@juniper.example?")
        #expect(offer.fromDomain == "From Anyone at juniper.example")
        var said: [String] = []
        conversation.say = { said.append($0) }
        await conversation.alwaysLoadImages(sender: offer.sender, domain: false)
        #expect(conversation.remember == nil)
        #expect(said.last == "Images from statements@juniper.example will load from now on", "\(said)")
        // Not now takes the offer back and remembers nobody.
        let again = try #require(await conversation.rememberChoices())
        #expect(again.sender == "statements@juniper.example")
    }

    @Test func viewSourceOpensAWindowWithRustsText() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        var opened: [SourceData] = []
        model.conversation.showSource = { opened.append($0) }
        await model.conversation.viewSource()
        let found = try #require(opened.first)
        #expect(found.title == "Message Source")
        #expect(found.text.contains("Subject: Photos from the lake"))
        #expect(found.fileName == "Photos from the lake.eml")
        // Save As writes the bytes as they came, under Rust's name.
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("penguin-source-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let window = SourceModel(found)
        var asked: String?
        window.chooseFile = { name in
            asked = name
            return folder.appendingPathComponent(name)
        }
        await window.save()
        #expect(asked == "Photos from the lake.eml")
        #expect(try Data(contentsOf: folder.appendingPathComponent("Photos from the lake.eml")) == found.raw)
    }

    @Test func exportUsesRustsFileName() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("penguin-export-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        var names: [String] = []
        var said: [String] = []
        model.conversation.say = { said.append($0) }
        model.conversation.chooseFile = { name in
            names.append(name)
            return folder.appendingPathComponent(name)
        }
        await model.conversation.exportMessage()
        let eml = try #require(names.first)
        #expect(eml.hasPrefix("Photos from the lake ") && eml.hasSuffix(".eml"), "\(eml)")
        #expect(said.last == "Saved \(eml)", "\(said)")
        #expect(FileManager.default.fileExists(atPath: folder.appendingPathComponent(eml).path))
        await model.conversation.exportConversation()
        let whole = try #require(names.last)
        #expect(whole.hasSuffix(".mbox"), "\(whole)")
        // Two selected conversations go into one mbox named by their count.
        let keys = Set(model.rows.prefix(2).map(\.key))
        model.select(many: keys)
        model.chooseFile = { name in
            names.append(name)
            return folder.appendingPathComponent(name)
        }
        await model.exportSelection()
        let mbox = try #require(names.last)
        #expect(mbox.hasPrefix("2 conversations ") && mbox.hasSuffix(".mbox"), "\(mbox)")
        #expect(FileManager.default.fileExists(atPath: folder.appendingPathComponent(mbox).path))
        // Each came by mail and says so, as a saved attachment does.
        for name in [eml, whole, mbox] {
            let marked = try folder.appendingPathComponent(name)
                .resourceValues(forKeys: [.quarantinePropertiesKey]).quarantineProperties
            #expect(marked?["LSQuarantineAgentName"] as? String == "Penguin Mail", "\(name)")
        }
    }

    @Test func aClosedSourceWindowDropsItsText() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var opened = 0
        conversation.showSource = { _ in opened += 1 }
        // Rust's answer waits until the test lets it go.
        var release: CheckedContinuation<Void, Never>?
        conversation.sourcer = { handle, id in
            let answer = try await handle.source(messageId: id)
            await withCheckedContinuation { release = $0 }
            return answer
        }
        let asking = Task { await conversation.viewSource() }
        try await until("the answer to wait") { release != nil }
        conversation.leave()
        release?.resume()
        await asking.value
        #expect(opened == 0, "a source window opened for a conversation that left")
    }

    @Test func theTextSizeStepsAndComesBack() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        #expect(conversation.zoom == 1)
        await conversation.stepTextSize(1)
        #expect(conversation.zoom == 1.15)
        await conversation.stepTextSize(0)
        #expect(conversation.zoom == 1)
    }

    /// The photos make the source several megabytes long.
    @Test func theSourceWindowRenders() async throws {
        let (model, mail) = try await shown("Photos from the lake")
        defer { model.stop(); mail.close() }
        var opened: [SourceData] = []
        model.conversation.showSource = { opened.append($0) }
        await model.conversation.viewSource()
        let found = try #require(opened.first)
        #expect(found.text.utf8.count > 2_000_000, "\(found.text.utf8.count)")
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                SourceWindow(model: SourceModel(found)), named: dark ? "source-dark" : "source-light",
                dark: dark, size: CGSize(width: 640, height: 420))
            #expect(drawn > 500, "the source draws its text: \(drawn) inked pixels")
        }
    }

    @Test func rustHearsWhichConversationIsLookedAt() async throws {
        let (model, mail) = try await shown("Your September statement is ready")
        defer { model.stop(); mail.close() }
        let conversation = model.conversation
        var told: [Bool] = []
        conversation.tellViewed = { _, viewed in told.append(viewed) }
        conversation.isViewed = false
        #expect(told.isEmpty, "nobody is looking until the window says so")
        conversation.isViewed = true
        #expect(told == [true])
        // Rust makes the next conversation anew, so it hears it again.
        let other = try #require(model.rows.first { $0.key != conversation.key })
        model.select(thread: other.key)
        try await until("the next conversation") { conversation.key == other.key }
        #expect(told == [true, true])
        // Another app came to the front.
        conversation.isViewed = false
        #expect(told == [true, true, false])
    }

    @Test func saveAsOffersANameEveryDiskTakes() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let conversation = Conversation(mail: mail)
        var asked: String?
        conversation.chooseFile = { name in
            asked = name
            return nil
        }
        await conversation.save(
            AttachmentRow(
                id: "m/0", messageId: "m", filename: String(repeating: "a", count: 400) + "/plan.pdf",
                mimeType: "application/pdf", size: 1))
        let name = try #require(asked)
        #expect(name.utf8.count <= 240 && name.hasSuffix(".pdf") && !name.contains("/"))
    }

    @Test func aPageThatEndsItsProcessAgainAtOnceStaysBlank() {
        let page = WebPage.Coordinator()
        var drawn = 0
        page.needsWhole = { drawn += 1 }
        let first = ContinuousClock.now
        page.crashed(at: first)
        #expect(drawn == 0, "a page that never loaded is not drawn again")
        page.webView(WKWebView(), didFinish: nil)
        page.crashed(at: first)
        #expect(drawn == 1)
        page.crashed(at: first + .seconds(1))
        #expect(drawn == 1)
        page.crashed(at: first + .seconds(7))
        #expect(drawn == 2)
    }
}
