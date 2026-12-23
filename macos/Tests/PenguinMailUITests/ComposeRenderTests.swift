import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Draws the composer's parts off screen, to look at. With
/// `PENGUIN_RENDER_DIR` set the pictures land there.
@Suite(.serialized, .takesTurns) @MainActor
struct ComposeRenderTests {
    func model(_ mail: PenguinMail) async throws -> ComposeModel {
        var draft = try await mail.blank(account: nil)
        draft.to = ["ann@example.org"]
        draft.subject = "Contract"
        return ComposeModel(mail: mail, draft: draft)
    }

    @Test func theForwardedOriginalRowRenders() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        main.select(mailbox: .unified(standard: .inbox))
        try await until("the inbox") { main.listState == .loaded && !main.rows.isEmpty }
        let row = try #require(main.rows.first)
        let composing = ComposeModel(
            mail: mail, draft: try await mail.respond(kind: .forward, to: row.key, messageId: nil))
        let pictures = ThreadRowRenderTests()
        let size = CGSize(width: 520, height: 44)
        let shown = try pictures.render(
            ForwardedOriginal(model: composing), named: "forwarded-row", dark: false, size: size)
        #expect(shown > 100, "the row draws its title and its button: \(shown) inked pixels")
        await composing.dropForward()
        let removed = try pictures.render(
            ForwardedOriginal(model: composing), named: "forwarded-removed", dark: false, size: size)
        #expect(removed > 100, "the line offers Undo: \(removed) inked pixels")
        await composing.discard()
    }

    @Test func theSendLaterSheetRenders() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let composing = try await model(mail)
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                SendLaterSheet(model: composing), named: dark ? "send-later-dark" : "send-later-light",
                dark: dark, size: CGSize(width: 340, height: 420))
            #expect(drawn > 300, "the sheet draws its picker: \(drawn) inked pixels")
        }
    }

    @Test func theRecipientRowsRender() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let composing = try await model(mail)
        composing.to.typing = "Ann Lee <ann@example.org>, bo@example.org, notanaddress, "
        composing.cc.typing = "Mara Okafor <mara.okafor@example.org>, "
        composing.to.suggester = { _, _, _ in
            [
                RecipientSuggestion(
                    text: "Mara Okafor <mara.okafor@example.org>", name: "Mara Okafor",
                    email: "mara.okafor@example.org", cue: "example.org", spoken: "contact in example.org",
                    accounts: [1]),
                RecipientSuggestion(
                    text: "mark@example.org", name: nil, email: "mark@example.org",
                    cue: "from mail", spoken: "from mail", accounts: []),
            ]
        }
        composing.to.typing = "ma"
        let limit = ContinuousClock.now + .seconds(10)
        while composing.to.suggestions.isEmpty, ContinuousClock.now < limit {
            try await Task.sleep(for: .milliseconds(10))
        }
        let pictures = ThreadRowRenderTests()
        let drawn = try pictures.render(
            ComposeView(model: composing), named: "composer-recipients", dark: false,
            size: CGSize(width: 640, height: 420))
        #expect(drawn > 1500, "the composer draws its rows and chips: \(drawn) inked pixels")
    }

    @Test func theSentOfferRenders() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let sending = SendingModel(mail: mail)
        defer { sending.stop() }
        sending.apply(
            .offered(
                "Message sent",
                SaveOfferData(
                    account: 1, title: "Save Nina New to contacts in Fastmail?",
                    people: ["Nina New <nina@newplace.example>"])))
        let drawn = try ThreadRowRenderTests().render(
            SendingBanner(model: sending), named: "sent-offer", dark: false,
            size: CGSize(width: 480, height: 80))
        #expect(drawn > 200, "the banner draws its question: \(drawn) inked pixels")
    }

    @Test func theFromRowDrawsASuffixAndAMaskedAddress() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        defer { model.stop() }
        model.fromRow = FromRowData(
            base: "dana@fernwood.example", suffix: "+news", suffixes: true, masks: true,
            masked: false, shown: "dana+news@fernwood.example")
        let suffixed = try ThreadRowRenderTests().render(
            SenderExtras(model: model), named: "from-suffix", dark: false,
            size: CGSize(width: 520, height: 40))
        model.fromRow = FromRowData(
            base: "dana@fernwood.example", suffix: "", suffixes: false, masks: true,
            masked: true, shown: "quiet.owl.42@fastmail.example")
        let masked = try ThreadRowRenderTests().render(
            SenderExtras(model: model), named: "from-masked", dark: false,
            size: CGSize(width: 520, height: 40))
        #expect(suffixed > 100 && masked > 100)
    }

    @Test func theBodyDrawsStylesListsAndAQuote() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        var draft = try await mail.blank(account: nil)
        draft.html =
            "<h1>Plan</h1><p>Some <strong>bold</strong>, <em>slanted</em> and <a href=\"https://example.org\">linked</a> words.</p>"
            + "<ul><li>soup</li><li>salad</li></ul><ol><li>first</li><li>second</li></ol>"
            + "<blockquote><p>On Monday Ann wrote:</p><p>Shall we meet?</p></blockquote>"
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop() }
        let drawn = try ThreadRowRenderTests().render(
            ComposeView(model: model), named: "body", dark: false,
            size: CGSize(width: 640, height: 560))
        #expect(drawn > 500, "the body draws its lines: \(drawn) inked pixels")
    }

    @Test func fontsColorsAlignmentAndTheFilesLineDraw() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        var draft = try await mail.blank(account: nil)
        draft.html =
            "<p style=\"text-align: center\"><span style=\"font-family: Georgia,serif; font-size: 18pt\">A centered Georgia title</span></p>"
            + "<p>Some <span style=\"color: #ff0000\">red</span>, <span style=\"background-color: #fff59d\">highlighted</span>"
            + " and <u>underlined</u> words in <span style=\"font-family: 'Courier New',monospace\">Courier New</span>.</p>"
            + "<p style=\"text-align: right\">Signed on the right</p>"
        draft.attachments = [
            AttachmentFile(
                filename: "budget.pdf", mimeType: "application/pdf", data: Data(count: 48_000),
                contentId: nil)
        ]
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop() }
        let drawn = try ThreadRowRenderTests().render(
            ComposeView(model: model), named: "body-looks", dark: false,
            size: CGSize(width: 640, height: 560))
        #expect(drawn > 500, "the body draws its lines: \(drawn) inked pixels")
    }

    @Test func theMarkdownBarAndTheSourceAndThePreviewDraw() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        var draft = try await mail.blank(account: nil)
        draft.html = "<p>Hello <strong>Ann</strong></p>"
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop() }
        model.markdownPause = .milliseconds(20)
        model.body.select(NSRange(location: model.body.string.utf16.count, length: 0))
        model.body.insertText("\n## Next steps\n- call Ann")
        let limit = ContinuousClock.now + .seconds(30)
        while !model.markdownBarShown, ContinuousClock.now < limit {
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(model.markdownBarShown)
        let bar = try ThreadRowRenderTests().render(
            ComposeView(model: model), named: "markdown-bar", dark: false,
            size: CGSize(width: 640, height: 420))
        await model.switchFormat(to: .markdown)
        let source = try ThreadRowRenderTests().render(
            ComposeView(model: model), named: "markdown-source", dark: false,
            size: CGSize(width: 640, height: 420))
        #expect(bar > 300 && source > 300)
    }

    @Test func aBodyWithPicturesDraws() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 240, pixelsHigh: 90, bitsPerSample: 8,
            samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
        NSColor.systemTeal.setFill()
        NSRect(x: 0, y: 0, width: 240, height: 90).fill()
        NSGraphicsContext.restoreGraphicsState()
        var draft = try await mail.blank(account: nil)
        draft.html = "<p>See you soon.</p><p><img src=\"cid:logo@mailrs\" alt=\"logo\"></p><p><img src=\"https://example.com/missing.png\" alt=\"missing picture\"></p>"
        draft.attachments = [
            AttachmentFile(
                filename: "logo.png", mimeType: "image/png",
                data: rep.representation(using: .png, properties: [:])!, contentId: "logo@mailrs")
        ]
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop() }
        let drawn = try ThreadRowRenderTests().render(
            ComposeView(model: model), named: "pictures", dark: false,
            size: CGSize(width: 640, height: 420))
        #expect(drawn > 800)
    }

    @Test func theSaveTemplateSheetDrawsItsRefusal() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let draft = try await mail.blank(account: nil)
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop() }
        model.beginSavingTemplate()
        model.templateName = " "
        await model.saveTemplate()
        let drawn = try ThreadRowRenderTests().render(
            ComposeTemplateSheet(model: model), named: "template-sheet", dark: false,
            size: CGSize(width: 380, height: 220))
        #expect(drawn > 300)
    }

    @Test func theDescribePictureSheetDraws() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let draft = try await mail.blank(account: nil)
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop() }
        let drawn = try ThreadRowRenderTests().render(
            DescribePictureSheet(model: model, asked: .init(location: 0, alt: "Waves at dusk")),
            named: "describe-picture", dark: false, size: CGSize(width: 380, height: 200))
        #expect(drawn > 300)
    }
}
