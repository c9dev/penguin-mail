import AppKit
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Pictures in the body: picked, dropped, pasted and fetched, against a
/// demo core on its own thread.
@Suite(.serialized, .takesTurns) @MainActor
struct PicturesTests {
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

    /// A small PNG.
    func png(_ color: NSColor = .systemTeal) -> Data {
        let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 8, pixelsHigh: 8, bitsPerSample: 8,
            samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
        color.setFill()
        NSRect(x: 0, y: 0, width: 8, height: 8).fill()
        NSGraphicsContext.restoreGraphicsState()
        return rep.representation(using: .png, properties: [:])!
    }

    func file(_ name: String, _ data: Data) throws -> URL {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let url = folder.appendingPathComponent(name)
        try data.write(to: url)
        return url
    }

    func opened(html: String = "<p>Hello</p>", attachments: [AttachmentFile] = []) async throws
        -> (PenguinMail, ComposeModel)
    {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        var draft = try await mail.blank(account: nil)
        draft.html = html
        draft.attachments = attachments
        let model = ComposeModel(mail: mail, draft: draft)
        model.autosaveDelay = .seconds(600)
        return (mail, model)
    }

    @Test func aPictureThatSaysItIsHugeIsNotOpened() throws {
        func svg(_ side: Int) -> Data {
            Data(
                "<svg xmlns='http://www.w3.org/2000/svg' width='\(side)' height='\(side)'><rect width='9' height='9'/></svg>"
                    .utf8)
        }
        #expect(NSImage(sent: svg(64)) != nil)
        #expect(NSImage(sent: svg(30_000)) == nil)
        #expect(try #require(NSImage(data: svg(30_000))).pngData == nil)
        var small = png()
        #expect(NSImage(sent: small) != nil)
        // The width in the PNG's own header.
        small.replaceSubrange(16..<20, with: [0x7f, 0xff, 0xff, 0xff])
        #expect(NSImage(sent: small) == nil)
    }

    @Test func aPickedPictureGoesIntoTheBodyAndTheAttachments() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        let url = try file("Beach at dusk.png", png())
        model.body.insertText("Look: ")
        await model.attach([url], inline: true)
        let picture = try #require(model.attachments.first)
        #expect(model.attachments.count == 1)
        let cid = try #require(picture.contentId)
        #expect(picture.mimeType == "image/png")
        let spans = model.body.lines().flatMap(\.spans)
        let named = try #require(spans.first { $0.image != nil })
        #expect(named.image == "cid:\(cid)")
        #expect(named.text == "Beach at dusk")
        // The body draws an image, one character, and not its words.
        #expect(model.body.string.contains("\u{fffc}"))
        #expect(!model.body.string.contains("[Beach"))
        let drawn = model.body.storage.attribute(.attachment, at: 6, effectiveRange: nil) as? NSTextAttachment
        #expect(drawn?.image?.accessibilityDescription == "Beach at dusk")
    }

    @Test func theHtmlNamesThePictureByItsCid() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        await model.attach([try file("logo.png", png())], inline: true)
        let cid = try #require(model.attachments.first?.contentId)
        let html = model.draftData().html
        #expect(html.contains("cid:\(cid)"))
        #expect(html.contains("alt=\"logo\""))
        // And it opens again with the picture drawn.
        let again = ComposeModel(
            mail: mail, draft: { var d = model.draftData(); d.composer = model.draftData().composer; return d }())
        defer { again.stop() }
        #expect(again.body.string.contains("\u{fffc}"))
    }

    @Test func describePictureChangesTheWordsThePictureCarries() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        #expect(!model.canDescribePicture, "no picture yet")
        await model.attach([try file("IMG_0412.png", png())], inline: true)
        // The cursor stands after the picture it put in.
        #expect(model.canDescribePicture)
        #expect(model.canRun(.describePicture))
        model.run(.describePicture)
        let asked = try #require(model.describing)
        #expect(asked.alt == "IMG_0412")
        model.describePicture("  Waves at dusk on the beach ")
        #expect(model.describing == nil)
        #expect(model.draftData().html.contains("alt=\"Waves at dusk on the beach\""))
        let drawn = model.body.storage.attribute(.attachment, at: asked.location, effectiveRange: nil)
            as? NSTextAttachment
        #expect(drawn?.image?.accessibilityDescription == "Waves at dusk on the beach")
        #expect(model.body.string.contains("\u{fffc}"), "still drawn as a picture")
        // Text alone has nothing to describe.
        model.body.insertText(" and more")
        #expect(!model.canDescribePicture)
        model.beginDescribing()
        #expect(model.describing == nil)
    }

    @Test func aPictureMenuOffersDescribePicture() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        await model.attach([try file("logo.png", png())], inline: true)
        let view = NSTextView()
        view.textStorage?.setAttributedString(model.body.storage)
        let coordinator = BodyEditor.Coordinator(body: model.body)
        let event = try #require(
            NSEvent.mouseEvent(
                with: .rightMouseDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0,
                context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        let menu = try #require(coordinator.textView(view, menu: NSMenu(), for: event, at: 0))
        let item = try #require(menu.items.first)
        #expect(item.title == tr("Describe Picture…"))
        coordinator.describe(item)
        #expect(model.describing?.alt == "logo")
        let plain = try #require(coordinator.textView(view, menu: NSMenu(), for: event, at: 40))
        #expect(plain.items.isEmpty, "no picture there")
    }

    @Test func anAttachedFileOpensInQuickLookFromTheDraftsBytes() async throws {
        let url = try file("plan.txt", Data("as attached".utf8))
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        await model.attach([url], inline: false)
        // The file on disk changes; the draft keeps what was attached.
        try Data("changed since".utf8).write(to: url)
        var shown: URL?
        var closed: (@MainActor () -> Void)?
        model.quickLook = { url, done in
            shown = url
            closed = done
        }
        await model.previewAttachment(at: 0)
        let copy = try #require(shown)
        #expect(copy != url, "a copy, not the file the writer picked")
        #expect(try String(contentsOf: copy, encoding: .utf8) == "as attached")
        let marked = try copy.resourceValues(forKeys: [.quarantinePropertiesKey]).quarantineProperties
        #expect(marked?["LSQuarantineType"] as? String == "LSQuarantineTypeEmailAttachment")
        closed?()
        try await until("the copy goes") { !FileManager.default.fileExists(atPath: copy.path) }
        await model.previewAttachment(at: 5)
        #expect(shown == copy, "no file there, nothing shows")
    }

    @Test func aLinkFileInADraftIsNotShownInQuickLook() async throws {
        let url = try file("trip.webloc", Data("x".utf8))
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        await model.attach([url], inline: false)
        var shown = false
        model.quickLook = { _, _ in shown = true }
        await model.previewAttachment(at: 0)
        #expect(!shown)
        #expect(model.notice == "Could not open trip.webloc")
    }

    @Test func aDroppedNonPictureAttaches() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        await model.attach([try file("notes.txt", Data("words".utf8))], inline: true)
        #expect(model.attachments.count == 1)
        #expect(model.attachments[0].contentId == nil)
        #expect(model.body.lines().flatMap(\.spans).allSatisfy { $0.image == nil })
        // A picture sent to Attach Files stays a file.
        await model.attach([try file("photo.png", png())])
        #expect(model.attachments.count == 2)
        #expect(model.attachments[1].contentId == nil)
    }

    @Test func aPastedPictureArrivesWithItsAlt() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        #expect(model.pasted(image: png()))
        let span = try #require(model.body.lines().flatMap(\.spans).first { $0.image != nil })
        #expect(span.text == "Pasted image")
        #expect(model.attachments.first?.contentId != nil)
        #expect(!model.pasted(image: Data("not a picture".utf8)))
    }

    @Test func aPictureInMarkdownIsNamedInTheSource() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        await model.switchFormat(to: .markdown)
        await model.attach([try file("map.png", png())], inline: true)
        let cid = try #require(model.attachments.first?.contentId)
        #expect(model.body.string.contains("![map](cid:\(cid))"))
    }

    @Test func removingTheFileTakesThePictureOut() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        model.body.insertText("before ")
        await model.attach([try file("logo.png", png())], inline: true)
        model.body.insertText(" after")
        model.removeAttachment(at: 0)
        #expect(model.attachments.isEmpty)
        #expect(model.body.lines().flatMap(\.spans).allSatisfy { $0.image == nil })
        #expect(model.body.string.contains("before"))
        #expect(model.body.string.contains("after"))
    }

    @Test func aWebPictureIsDrawnWhenItArrives() async throws {
        let (mail, model) = try await opened(
            html: "<p>Best,</p><p><img src=\"https://example.com/logo.png\" alt=\"logo\"></p>")
        defer { model.stop(); mail.close() }
        model.webFetcher = { [png] _ in png(.systemRed) }
        #expect(model.body.string.contains("[logo]"), "the words stand in until it comes")
        model.fetchWebPictures()
        try await until("the picture") { model.body.string.contains("\u{fffc}") }
        #expect(!model.body.string.contains("[logo]"))
        // Still the same picture to Rust.
        #expect(model.draftData().html.contains("https://example.com/logo.png"))
    }

    @Test func aPictureThatDoesNotComeStaysAsItsAlt() async throws {
        let (mail, model) = try await opened(
            html: "<p><img src=\"https://example.com/logo.png\" alt=\"logo\"></p>")
        defer { model.stop(); mail.close() }
        var asked = 0
        model.webFetcher = { _ in asked += 1; return nil }
        model.fetchWebPictures()
        try await until("the ask") { asked > 0 }
        try await Task.sleep(for: .milliseconds(100))
        #expect(model.body.string.contains("[logo]"))
        #expect(!model.body.string.contains("\u{fffc}"))
    }

    @Test func aQuotedPictureIsNeverAsked() async throws {
        let (mail, model) = try await opened(
            html: "<blockquote><p><img src=\"https://tracker.example/p.png\" alt=\"tracker\"></p></blockquote>")
        defer { model.stop(); mail.close() }
        var asked = 0
        model.webFetcher = { _ in asked += 1; return nil }
        model.fetchWebPictures()
        try await Task.sleep(for: .milliseconds(150))
        #expect(asked == 0)
    }

    @Test func aWebPictureArrivingAfterTheComposerClosedIsDropped() async throws {
        let (mail, model) = try await opened(
            html: "<p><img src=\"https://example.com/logo.png\" alt=\"logo\"></p>")
        defer { mail.close() }
        let (gate, release) = AsyncStream<Void>.makeStream()
        let late = png(.systemRed)
        model.webFetcher = { _ in
            for await _ in gate { break }
            return late
        }
        model.fetchWebPictures()
        await Task.yield()
        model.stop()
        release.yield()
        try await Task.sleep(for: .milliseconds(200))
        #expect(model.body.images.isEmpty, "a closed window draws nothing late")
        #expect(model.body.string.contains("[logo]"))
    }
}
