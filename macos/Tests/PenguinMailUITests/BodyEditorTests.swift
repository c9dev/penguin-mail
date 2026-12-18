import AppKit
import PenguinMailFFI
import Testing

@testable import PenguinMailUI

/// The body's text view over its storage: what the writer types, the lines
/// Rust reads from it, and what Undo takes back.
@Suite @MainActor
struct BodyEditorTests {
    func plain(_ text: String) -> BodyLine {
        BodyLine(
            kind: .paragraph, quote: 0,
            spans: text.isEmpty
                ? []
                : [
                    BodySpan(
                        text: text, bold: false, italic: false, strike: false, code: false,
                        link: nil, image: nil)
                ])
    }

    /// A text view in a window, so that it has an undo manager as the
    /// composer's has.
    func shown(_ body: BodyText) -> (NSWindow, BodyTextView) {
        let view = BodyEditor.makeTextView(body: body)
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
        scroll.documentView = view
        let window = NSWindow(
            contentRect: scroll.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = scroll
        window.makeFirstResponder(view)
        return (window, view)
    }

    @Test func typingAWordThenBoldInTheMiddleReadsBackAsOneStrongRun() {
        let body = BodyText(lines: [plain("")])
        body.insertText("make this word bold")
        body.select(NSRange(location: 10, length: 4))
        body.toggle(.bold)
        let spans = body.lines()[0].spans
        #expect(spans.map(\.text) == ["make this ", "word", " bold"])
        #expect(spans.map(\.bold) == [false, true, false])
        #expect(body.html().contains("<strong>word</strong>"))
    }

    @Test func aWordTypedAfterBoldWithNoSelectionIsBold() {
        let body = BodyText(lines: [plain("")])
        let (window, view) = shown(body)
        _ = window
        view.insertText("a ", replacementRange: NSRange(location: 0, length: 0))
        body.selection = view.selectedRange()
        body.toggle(.bold)
        #expect(body.isActive(.bold))
        view.insertText("strong", replacementRange: view.selectedRange())
        let spans = body.lines()[0].spans
        #expect(spans.map(\.text) == ["a ", "strong"])
        #expect(spans.map(\.bold) == [false, true])
    }

    @Test func undoTakesBackTheFormattingToo() {
        let body = BodyText(lines: [plain("hello world")])
        let (window, view) = shown(body)
        _ = window
        view.undoManager?.removeAllActions()
        body.selection = NSRange(location: 0, length: 5)
        view.setSelectedRange(body.selection)
        body.toggle(.bold)
        #expect(body.lines()[0].spans.first?.bold == true)
        view.undoManager?.undo()
        #expect(body.string == "hello world")
        #expect(body.lines()[0].spans.allSatisfy { !$0.bold })
        view.undoManager?.redo()
        #expect(body.lines()[0].spans.first?.bold == true)
    }

    @Test func aReplyKeepsItsQuoteAsAQuote() {
        let html = "<p>Thanks.</p><blockquote><p>On Monday Ann wrote:</p><p>Shall we meet?</p></blockquote>"
        let body = BodyText(lines: bodyLines(html: html))
        let quoted = body.lines().filter { $0.quote == 1 }
        #expect(quoted.map { $0.spans.map(\.text).joined() }.contains("Shall we meet?"))
        // Typing above the quote leaves it a quote.
        body.select(NSRange(location: 0, length: 0))
        body.insertText("Yes. ")
        let again = bodyLines(html: body.html())
        #expect(again.filter { $0.quote == 1 }.count == quoted.count)
        #expect(body.string.hasPrefix("Yes. Thanks."))
    }

    @Test func returnInAListStartsTheNextItemAndAnEmptyOneEndsTheList() {
        let body = BodyText(lines: [plain("soup")])
        body.select(NSRange(location: 0, length: 0))
        body.toggle(list: .bullets)
        #expect(body.string == "• soup")
        body.select(NSRange(location: body.string.utf16.count, length: 0))
        #expect(body.returnPressed())
        #expect(body.lines().map(\.kind) == [.bullet, .bullet], "\(body.string.debugDescription)")
        #expect(body.string == "• soup\n• ")
        body.insertText("salad")
        #expect(body.string == "• soup\n• salad")
        // Return at the end of an item starts the next; on an empty one it
        // ends the list.
        body.select(NSRange(location: body.string.utf16.count, length: 0))
        #expect(body.returnPressed())
        #expect(body.lines().map(\.kind) == [.bullet, .bullet, .bullet])
        #expect(body.returnPressed())
        #expect(body.lines().map(\.kind) == [.bullet, .bullet, .paragraph])
        #expect(body.string == "• soup\n• salad\n")
    }

    @Test func numberedItemsKeepCountingAndBackspaceTakesTheMarkerOff() {
        let body = BodyText(lines: [plain("one"), plain("two"), plain("three")])
        body.select(NSRange(location: 0, length: body.string.utf16.count))
        body.toggle(list: .numbers)
        #expect(body.string == "1. one\n2. two\n3. three")
        // The cursor just after the second marker: Backspace ends that item.
        body.select(NSRange(location: 10, length: 0))
        #expect(body.backspacePressed())
        #expect(body.lines().map(\.kind) == [.numbered, .paragraph, .numbered])
        #expect(body.string == "1. one\ntwo\n1. three")
    }

    @Test func returnAfterAHeadingStartsAParagraph() {
        var heading = plain("Agenda")
        heading.kind = .heading(level: 1)
        let body = BodyText(lines: [heading])
        body.select(NSRange(location: 6, length: 0))
        #expect(body.returnPressed())
        #expect(body.lines().map(\.kind) == [.heading(level: 1), .paragraph])
    }

    @Test func textPastedFromAnotherAppTakesTheBodysFonts() {
        let body = BodyText(lines: [plain("")])
        let (window, view) = shown(body)
        _ = window
        let odd = NSAttributedString(
            string: "Fancy words",
            attributes: [
                .font: NSFont(name: "Zapfino", size: 30) ?? NSFont.boldSystemFont(ofSize: 30),
                .foregroundColor: NSColor.red,
            ])
        view.insertText(odd, replacementRange: NSRange(location: 0, length: 0))
        body.selection = view.selectedRange()
        body.normalize()
        let font = body.storage.attribute(.font, at: 0, effectiveRange: nil) as? NSFont
        #expect(font?.pointSize == BodyStyle.size)
        let color = body.storage.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor
        #expect(color == NSColor.labelColor)
    }

    @Test func theBodyEditorSpellChecksWhileTyping() {
        let body = BodyText(lines: [plain("")])
        let view = BodyEditor.makeTextView(body: body)
        #expect(view.isContinuousSpellCheckingEnabled)
        #expect(view.isRichText)
        #expect(view.allowsUndo)
    }

    @Test func aMarkerIsNotWhatTheWriterTypesNext() {
        let body = BodyText(lines: [plain("soup")])
        body.select(NSRange(location: 0, length: 0))
        body.toggle(list: .bullets)
        let view = BodyEditor.makeTextView(body: body)
        let coordinator = BodyEditor.Coordinator(body: body)
        let marked = BodyStyle.marker(for: .bullet, number: 1, quote: 0).attributes(at: 0, effectiveRange: nil)
        let kept = coordinator.textView(view, shouldChangeTypingAttributes: [:], toAttributes: marked)
        #expect(kept[BodyKey.marker] == nil)
        #expect(kept[BodyKey.kind] as? String == "bullet")
    }

    @Test func aClickOpensOnlyWebAndMailLinks() {
        #expect(BodyEditor.openable(URL(string: "https://example.org/a")!) != nil)
        #expect(BodyEditor.openable("mailto:ann@example.org") != nil)
        #expect(BodyEditor.openable(URL(string: "HTTP://example.org")!) != nil)
        for hostile in ["file:///etc/passwd", "javascript:alert(1)", "ssh://host", "x-apple.systempreferences:", "tel:123"] {
            #expect(BodyEditor.openable(hostile) == nil, "\(hostile) is not opened")
        }
    }

    @Test func eachParagraphStyleReadsBackAsItself() {
        let body = BodyText(lines: [plain("words")])
        body.select(NSRange(location: 2, length: 0))
        for kind: BodyKind in [
            .heading(level: 1), .heading(level: 2), .heading(level: 3), .code, .paragraph,
        ] {
            body.setKind(kind)
            #expect(body.lines().map(\.kind) == [kind])
            #expect(body.paragraphKind == kind)
            #expect(body.string == "words")
            // Rust reads the same kind from what goes out.
            #expect(bodyLines(html: body.html()).contains { $0.kind == kind && !$0.spans.isEmpty })
        }
    }

    @Test func aListLineMarksNoParagraphStyle() {
        let body = BodyText(lines: [plain("soup")])
        body.select(NSRange(location: 0, length: 0))
        body.toggle(list: .bullets)
        #expect(body.paragraphKind == .bullet)
        let model = FormatCommand.allCases.filter { $0.paragraph != nil }
        #expect(model.allSatisfy { $0.paragraph != body.paragraphKind })
        // A heading style turns the item back into words with the style.
        body.setKind(.heading(level: 2))
        #expect(body.string == "soup")
    }

    @Test func clearFormattingTakesEveryStyleOffTheSelection() {
        let styled = BodyLine(
            kind: .heading(level: 1), quote: 0,
            spans: [
                BodySpan(
                    text: "Big ", bold: false, italic: true, strike: false, code: false, link: nil,
                    image: nil),
                BodySpan(
                    text: "linked", bold: true, italic: false, strike: true, code: false,
                    link: "https://example.org", image: nil),
            ])
        let body = BodyText(lines: [styled])
        body.select(NSRange(location: 0, length: body.string.utf16.count))
        body.clearFormatting()
        let line = body.lines()[0]
        #expect(line.kind == .paragraph)
        #expect(line.spans.count == 1)
        #expect(line.spans[0].text == "Big linked")
        #expect(!line.spans[0].bold && !line.spans[0].italic && !line.spans[0].strike)
        #expect(line.spans[0].link == nil)
    }

    @Test func clearFormattingOnAPartLeavesTheRestStyled() {
        let line = BodyLine(
            kind: .paragraph, quote: 0,
            spans: [
                BodySpan(
                    text: "all bold here", bold: true, italic: false, strike: false, code: false,
                    link: nil, image: nil)
            ])
        let body = BodyText(lines: [line])
        body.select(NSRange(location: 4, length: 4))
        body.clearFormatting()
        let spans = body.lines()[0].spans
        #expect(spans.map(\.text) == ["all ", "bold", " here"])
        #expect(spans.map(\.bold) == [true, false, true])
    }

    @Test func clearFormattingKeepsTheQuoteItIsNotTheWritersStyle() {
        var quoted = plain("they wrote")
        quoted.quote = 1
        let body = BodyText(lines: [plain("mine"), quoted])
        body.select(NSRange(location: 0, length: 0))
        body.clearFormatting()
        #expect(body.lines().map(\.quote) == [0, 1])
    }

    @Test func quoteLevelAddsAndRemovesAMark() {
        let body = BodyText(lines: [plain("one"), plain(""), plain("two")])
        body.select(NSRange(location: 0, length: body.string.utf16.count))
        body.quote(by: 1)
        // A line with no words has nothing to quote.
        #expect(body.lines().map(\.quote) == [1, 0, 1])
        body.quote(by: 1)
        #expect(body.lines().map(\.quote) == [2, 0, 2])
        body.quote(by: -1)
        body.quote(by: -1)
        body.quote(by: -1)
        #expect(body.lines().map(\.quote) == [0, 0, 0])
        body.quote(by: 1)
        #expect(bodyLines(html: body.html()).contains { $0.quote == 1 })
    }

    @Test func strikethroughAndCodeToggleLikeBold() {
        let body = BodyText(lines: [plain("make this strike and code")])
        body.select(NSRange(location: 5, length: 4))
        body.toggle(.strike)
        #expect(body.isActive(.strike))
        body.select(NSRange(location: 21, length: 4))
        body.toggle(.code)
        #expect(body.isActive(.code))
        let spans = body.lines()[0].spans
        #expect(spans.filter(\.strike).map(\.text) == ["this"])
        #expect(spans.filter(\.code).map(\.text) == ["code"])
        #expect(body.html().contains("<del"))
        #expect(body.html().contains("<code"))
    }
}
