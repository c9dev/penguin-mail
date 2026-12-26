import AppKit
import PenguinMailTestSupport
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

    /// The line starts are kept between keys, so every way the characters can
    /// change has to drop them.
    @Test func theLineStartsFollowEveryChange() {
        let body = BodyText(lines: [plain("one"), plain("two"), plain("three")])
        let (window, view) = shown(body)
        _ = window
        func fresh() -> [Int] {
            [0] + body.string.utf16.enumerated().filter { $0.element == 10 }.map { $0.offset + 1 }
        }
        func check(_ what: Comment) { #expect(body.lineStarts() == fresh(), what) }
        check("opened")
        view.insertText("a\nb\n", replacementRange: NSRange(location: 1, length: 0))
        check("typed")
        view.insertText("\n", replacementRange: NSRange(location: 0, length: 1))
        check("as long as before, with a line more")
        view.undoManager?.undo()
        check("undone")
        body.select(NSRange(location: 0, length: body.storage.length))
        body.toggle(list: .bullets)
        check("a list")
        body.storage.beginEditing()
        body.storage.replaceCharacters(in: NSRange(location: 0, length: 1), with: "\n")
        check("in the middle of an edit")
        body.storage.endEditing()
        check("after it")
        body.load([plain("new"), plain("body")])
        check("loaded")
        body.load(markdown: "x\ny\nz")
        check("as source")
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

    @Test func returnOverSelectedWordsInAListStartsTheNextItem() {
        let body = BodyText(lines: [plain("soup today"), plain("salad"), plain("bread rolls")])
        body.select(NSRange(location: 0, length: body.string.utf16.count))
        body.toggle(list: .bullets)
        #expect(body.string == "• soup today\n• salad\n• bread rolls")
        // " today" in the first item.
        body.select(NSRange(location: 6, length: 6))
        #expect(body.returnPressed())
        #expect(body.string == "• soup\n• \n• salad\n• bread rolls")
        #expect(body.lines().map(\.kind) == [.bullet, .bullet, .bullet, .bullet])
        // From the end of "soup" into "bread ", across two items between.
        let from = 6, to = (body.string as NSString).range(of: "rolls").location
        body.select(NSRange(location: from, length: to - from))
        #expect(body.returnPressed())
        #expect(body.string == "• soup\n• rolls")
        #expect(body.lines().map(\.kind) == [.bullet, .bullet])
        #expect(body.selection == NSRange(location: 9, length: 0), "the cursor starts the new item")
    }

    @Test func returnAfterAHeadingStartsAParagraph() {
        var heading = plain("Agenda")
        heading.kind = .heading(level: 1)
        let body = BodyText(lines: [heading])
        body.select(NSRange(location: 6, length: 0))
        #expect(body.returnPressed())
        #expect(body.lines().map(\.kind) == [.heading(level: 1), .paragraph])
        body.insertText("First")
        #expect(body.lines().map(\.kind) == [.heading(level: 1), .paragraph])
        // Before its words, Return makes room above and the heading stays one.
        body.select(NSRange(location: 0, length: 0))
        #expect(body.returnPressed())
        #expect(body.lines().map(\.kind) == [.paragraph, .heading(level: 1), .paragraph])
        #expect(body.string == "\nAgenda\nFirst")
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

    @Test func wordsTypedAfterALinkAreNotPartOfIt() {
        var linked = plain("our page")
        linked.spans[0].link = "https://example.org"
        let body = BodyText(lines: [linked])
        let (window, view) = shown(body)
        defer { withExtendedLifetime(window) {} }
        let coordinator = BodyEditor.Coordinator(body: body)
        view.delegate = coordinator
        view.setSelectedRange(NSRange(location: 8, length: 0))
        view.insertText(" is new", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(body.lines()[0].spans.map(\.text) == ["our page", " is new"])
        #expect(body.lines()[0].spans.map(\.link) == ["https://example.org", nil])
        // Inside the link the words belong to it.
        view.setSelectedRange(NSRange(location: 3, length: 0))
        view.insertText(" own", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(body.lines()[0].spans.map(\.text) == ["our own page", " is new"])
    }

    @Test func aCorrectedWordKeepsItsLook() {
        var bold = plain("teh")
        bold.spans[0].bold = true
        var linked = plain("teh")
        linked.spans[0].link = "https://example.org"
        for line in [bold, linked] {
            var whole = plain("see ")
            whole.spans += line.spans + plain(" now").spans
            let body = BodyText(lines: [whole])
            let (window, view) = shown(body)
            defer { withExtendedLifetime(window) {} }
            let coordinator = BodyEditor.Coordinator(body: body)
            view.delegate = coordinator
            // As the spelling popover and autocorrection do it, with the
            // cursor elsewhere.
            view.setSelectedRange(NSRange(location: 11, length: 0))
            view.insertText("the", replacementRange: NSRange(location: 4, length: 3))
            var want = line.spans[0]
            want.text = "the"
            #expect(body.lines()[0].spans.dropFirst().first == want, "\(body.lines()[0].spans)")
            // As the context menu does it, with the word selected.
            view.setSelectedRange(NSRange(location: 4, length: 3))
            view.changeSpelling(NSTextField(labelWithString: "thee"))
            want.text = "thee"
            #expect(body.lines()[0].spans.dropFirst().first == want, "\(body.lines()[0].spans)")
        }
    }

    @Test func keysBelongToTheInputMethodWhileItComposes() {
        let view = NSTextView(frame: NSRect(x: 0, y: 0, width: 100, height: 20))
        #expect(!RecipientRow.composing(view) && !RecipientRow.composing(nil))
        view.setMarkedText(
            "たな", selectedRange: NSRange(location: 2, length: 0),
            replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(RecipientRow.composing(view))
        view.unmarkText()
        #expect(!RecipientRow.composing(view))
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

    @Test func aTableGoesOutAsItCameIn() {
        let html =
            "<table><tr><th>Day</th><th align=\"right\">Dish</th></tr>"
            + "<tr><td>Mon</td><td align=\"right\">a | b</td></tr></table>"
        let lines = bodyLines(html: html)
        #expect(lines.contains { $0.kind == .tableRow })
        let body = BodyText(lines: lines)
        #expect(body.lines().map(\.table) == lines.map(\.table))
        #expect(body.html() == bodyHtml(lines: lines))
        #expect(body.html().contains("<table"))
        // Return after the last row starts a paragraph.
        let last = (body.string as NSString).range(of: "a | b")
        body.select(NSRange(location: NSMaxRange(last), length: 0))
        #expect(body.returnPressed())
        body.insertText("Bye")
        let after = body.lines()
        #expect(after.filter { $0.kind == .tableRow }.count == 2)
        #expect(after.first { $0.spans.map(\.text).joined() == "Bye" }?.kind == .paragraph)
        // At the start of the first row it makes room above the table.
        body.select(NSRange(location: (body.string as NSString).range(of: "Day").location, length: 0))
        #expect(body.returnPressed())
        #expect(body.lines().filter { $0.table?.header == true }.count == 1)
        #expect(body.lines().filter { $0.kind == .tableRow }.count == 2)
        // Made a paragraph, a row lets go of its table.
        body.select(NSRange(location: 0, length: body.string.utf16.count))
        body.setKind(.paragraph)
        #expect(body.lines().allSatisfy { $0.table == nil })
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

    @Test func fontSizeColorsUnderlineAndAlignmentReadBackAsRustSentThem() {
        var span = BodySpan(
            text: "Hello", bold: true, italic: false, strike: false, code: false, link: nil,
            image: nil)
        span.underline = true
        span.font = .georgia
        span.size = 14
        span.color = "#0000ff"
        span.highlight = "#fff59d"
        let courier = BodySpan(
            text: " typed", bold: false, italic: false, strike: false, code: false, link: nil,
            image: nil, font: .courier)
        let line = BodyLine(kind: .paragraph, quote: 0, spans: [span, courier], align: .center)
        let body = BodyText(lines: [line])
        #expect(body.lines() == [line], "Courier New is a face, not code")
        let font = body.storage.attribute(.font, at: 0, effectiveRange: nil) as? NSFont
        #expect(font?.familyName == "Georgia")
        #expect(font?.pointSize == 14)
        let paragraph = body.storage.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle
        #expect(paragraph?.alignment == .center)
    }

    @Test func looksChangeTheSelectionAndBoldKeepsThem() {
        let body = BodyText(lines: [plain("make this word red")])
        body.select(NSRange(location: 10, length: 4))
        body.setLooks {
            $0.color = "#ff0000"
            $0.face = .verdana
            $0.points = 18
        }
        body.toggle(.bold)
        body.toggle(.underline)
        let spans = body.lines()[0].spans
        #expect(spans.map(\.text) == ["make this ", "word", " red"])
        #expect(spans[1].color == "#ff0000" && spans[1].font == .verdana && spans[1].size == 18)
        #expect(spans[1].bold && spans[1].underline)
        #expect(spans[0].color == nil && spans[2].font == nil)
        #expect(body.isActive(.underline))
        body.align(.right)
        #expect(body.alignment == .right)
        #expect(body.lines()[0].align == .right)
        body.select(NSRange(location: 0, length: body.string.utf16.count))
        body.clearFormatting()
        let cleared = body.lines()[0]
        #expect(cleared.align == nil)
        #expect(cleared.spans.count == 1 && cleared.spans[0].color == nil)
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

/// The system's spell checker is shared by every test, so these take turns.
@Suite(.serialized, .takesTurns) @MainActor
struct SpellingTests {
    func opened() async throws -> (PenguinMail, ComposeModel) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = ComposeModel(mail: mail, draft: try await mail.blank(account: nil))
        return (mail, model)
    }

    @Test func theDocumentTakesTheAccountsLanguage() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        let view = BodyEditor.makeTextView(body: model.body)
        let before = NSSpellChecker.shared.language()
        let other = try #require(
            SpellingLanguages.installed.first { $0 != before && $0.hasPrefix("en") }
                ?? SpellingLanguages.installed.first { $0 != before })
        defer { NSSpellChecker.shared.setLanguage(before) }
        model.body.spelling = SpellingForData(languages: [other], words: [])
        #expect(NSSpellChecker.shared.language() == other)
        _ = view
    }

    @Test func aKeptWordIsIgnoredInThisDocument() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        let view = BodyEditor.makeTextView(body: model.body)
        let tag = view.spellCheckerDocumentTag
        let word = "qzxvwpl"
        let checker = NSSpellChecker.shared
        func misspelled() -> Bool {
            checker.checkSpelling(
                of: word, startingAt: 0, language: nil, wrap: false,
                inSpellDocumentWithTag: tag, wordCount: nil
            ).location != NSNotFound
        }
        #expect(misspelled())
        model.body.spelling = SpellingForData(languages: [], words: [word])
        #expect(!misspelled(), "the kept word is not marked")
        checker.setIgnoredWords([], inSpellDocumentWithTag: tag)
    }

    @Test func learningAWordTellsRust() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        await model.start()
        var taught: [String] = []
        model.body.learnInSystem = { taught.append($0) }
        _ = BodyEditor.makeTextView(body: model.body)
        model.body.insertText("a Penguinmail word")
        // The context menu's own Learn Spelling is made to say so.
        let menu = NSMenu()
        let learn = NSMenuItem(title: "Learn Spelling", action: Selector(("learnSpelling:")), keyEquivalent: "")
        menu.addItem(learn)
        let coordinator = BodyEditor.Coordinator(body: model.body)
        _ = coordinator.textView(try #require(model.body.view), menu: menu, for: NSEvent(), at: 4)
        #expect(learn.action == #selector(BodyEditor.Coordinator.learn(_:)))
        #expect(learn.representedObject as? String == "Penguinmail")
        coordinator.learn(learn)
        #expect(taught == ["Penguinmail"])
        let limit = ContinuousClock.now + .seconds(30)
        var kept: [String] = []
        while !kept.contains("penguinmail"), ContinuousClock.now < limit {
            try await Task.sleep(for: .milliseconds(10))
            kept = try await mail.spelling().words
        }
        #expect(kept == ["penguinmail"])
    }

    @Test func theFromRowMovesTheLanguage() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        let people = try await mail.spelling().accounts
        let (first, second) = (people[0], people[1])
        try await mail.setSpellLanguages(account: first.id, languages: ["en_GB"])
        try await mail.setSpellLanguages(account: second.id, languages: ["cs"])
        await model.start()
        let mine = model.identities
        let start = try #require(mine.first { $0.account == model.account })
        #expect(model.body.spelling?.languages == (start.account == first.id ? ["en_GB"] : start.account == second.id ? ["cs"] : []))
        let other = try #require(mine.first { $0.account == (start.account == first.id ? second.id : first.id) })
        await model.changeFrom(other)
        #expect(model.body.spelling?.languages == (other.account == first.id ? ["en_GB"] : ["cs"]))
    }

    @Test func aWordLearnedAfterTheComposerClosedIsStillKept() async throws {
        let (mail, model) = try await opened()
        defer { mail.close() }
        model.stop()
        await model.learned("Lateword")
        #expect(try await mail.spelling().words == ["lateword"])
    }
}
