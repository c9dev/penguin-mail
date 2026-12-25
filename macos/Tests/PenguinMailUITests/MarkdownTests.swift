import AppKit
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Writing in Markdown, the bar that offers it, and Markdown pasted into a
/// styled body, against a demo core on its own thread.
@Suite(.serialized, .takesTurns) @MainActor
struct MarkdownTests {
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

    func opened(html: String = "<p>Hello <strong>Ann</strong></p>") async throws -> (PenguinMail, ComposeModel) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        var draft = try await mail.blank(account: nil)
        draft.html = html
        let model = ComposeModel(mail: mail, draft: draft)
        model.autosaveDelay = .seconds(600)
        return (mail, model)
    }

    @Test func writingInMarkdownKeepsTheWordsAndShowsTheSource() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        await model.switchFormat(to: .markdown)
        #expect(model.format == .markdown)
        #expect(model.body.isMarkdown)
        #expect(model.body.string.contains("Hello **Ann**"))
        let font = model.body.storage.attribute(.font, at: 0, effectiveRange: nil) as? NSFont
        #expect(font?.isFixedPitch == true, "the source is monospaced")
        let data = model.draftData()
        #expect(data.format == .markdown)
        #expect(data.markdown.contains("Hello **Ann**"))
        #expect(data.html.isEmpty)
        #expect(model.notice == tr("Editing as Markdown"))
        // The styles are Rust's to read from source, so none is offered.
        #expect(!model.canFormat)
        #expect(model.canRun(.turnMarkdownIntoFormatting))
        #expect(!model.canRun(.writeInMarkdown))
    }

    @Test func formatTurnsTheSourceIntoStyles() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        await model.switchFormat(to: .markdown)
        model.body.select(NSRange(location: model.body.string.utf16.count, length: 0))
        model.body.insertText("\n\n## Next steps")
        await model.formatMarkdown()
        #expect(model.format == .rich)
        let lines = model.body.lines()
        #expect(lines.flatMap(\.spans).contains { $0.bold && $0.text == "Ann" })
        #expect(lines.contains { $0.kind == .heading(level: 2) })
        #expect(model.draftData().html.contains("<strong>Ann</strong>"))
        #expect(model.notice == tr("Markdown formatted"))
    }

    @Test func aMessageThatOpensAsMarkdownShowsItsSource() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        let draft = try await mail.switchFormat(draft: model.draftData(), to: .markdown)
        let again = ComposeModel(mail: mail, draft: draft)
        defer { again.stop() }
        #expect(again.format == .markdown)
        #expect(again.body.string.contains("Hello **Ann**"))
        #expect(again.draftData().markdown == draft.markdown)
    }

    @Test func typedMarkdownShowsTheBarAfterAPause() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        model.markdownPause = .milliseconds(40)
        model.body.insertText("## Agenda\n- first\n- second")
        #expect(!model.markdownBarShown, "not before the writer rests")
        try await until("the bar") { model.markdownBarShown }
        await model.formatTyped()
        #expect(!model.markdownBarShown)
        #expect(model.body.lines().contains { $0.kind == .heading(level: 2) })
        #expect(model.body.lines().contains { $0.kind == .bullet })
    }

    @Test func aClosedBarStaysClosed() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        model.markdownPause = .milliseconds(40)
        model.body.insertText("## Agenda")
        try await until("the bar") { model.markdownBarShown }
        model.dismissMarkdownBar()
        #expect(!model.markdownBarShown)
        model.body.insertText("\n- more")
        try await Task.sleep(for: .milliseconds(300))
        #expect(!model.markdownBarShown, "it stays closed for this message")
    }

    @Test func prose_andStyledCopies_andSourceAreNotPastedAsRichText() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        #expect(!model.pasted(text: "Thanks, see you soon.", types: ["text/plain"]))
        #expect(!model.pasted(text: "# Notes\n\n- one", types: ["text/html", "text/plain"]))
        #expect(model.pastedAsRich == nil)
        await model.switchFormat(to: .markdown)
        #expect(!model.pasted(text: "# Notes\n\n- one", types: ["text/plain"]))
    }

    @Test func pastedMarkdownArrivesStyledAndPlainTextUndoesIt() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        model.body.insertText("Before. ")
        #expect(model.pasted(text: "# Notes\n\n- one\n- two", types: ["text/plain"]))
        let lines = model.body.lines()
        #expect(lines.contains { $0.kind == .heading(level: 1) })
        #expect(lines.filter { $0.kind == .bullet }.count == 2)
        #expect(model.pastedAsRich != nil)
        #expect(model.notice == tr("Pasted as rich text"))
        model.pasteAsPlainText()
        #expect(model.body.string.contains("# Notes\n\n- one\n- two"))
        #expect(model.body.lines().allSatisfy { $0.kind == .paragraph })
        #expect(model.body.string.hasPrefix("Before. "))
        #expect(model.pastedAsRich == nil)
    }

    @Test func aPasteTheWriterEditedIsNotTakenBack() async throws {
        let (mail, model) = try await opened(html: "")
        defer { model.stop(); mail.close() }
        #expect(model.pasted(text: "# Notes\n\n- one", types: ["text/plain"]))
        model.body.insertText("x")
        #expect(model.pastedAsRich == nil, "an edit ends the offer")
    }

    @Test func aSwitchAnsweredAfterTheComposerClosedIsDropped() async throws {
        let (mail, model) = try await opened()
        defer { mail.close() }
        let (gate, release) = AsyncStream<Void>.makeStream()
        let sent = model.draftData()
        var late = sent
        late.format = .markdown
        late.markdown = "late **words**"
        late.html = ""
        let answer = late
        model.formatChanger = { _, _ in
            for await _ in gate { break }
            return answer
        }
        let switching = Task { await model.switchFormat(to: .markdown) }
        await Task.yield()
        model.stop()
        release.yield()
        await switching.value
        #expect(model.format == .rich, "a closed window changes nothing")
        #expect(!model.body.string.contains("late"))
    }

    @Test func thePreviewShowsTheMessageAsItGoesOut() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        model.setPreviewing(true, dark: false)
        #expect(model.previewing)
        #expect(model.previewPage.contains("<strong>Ann</strong>"))
        #expect(model.previewPage.contains("script-src 'none'"))
        await model.switchFormat(to: .markdown)
        #expect(!model.previewing, "switching puts the body back")
        model.setPreviewing(true, dark: true)
        #expect(model.previewPage.contains("<strong>Ann</strong>"))
        #expect(model.previewPage.contains("invert"))
        model.setPreviewing(false, dark: true)
        #expect(!model.previewing)
    }
}
