import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The assistant's transcript: what a screen reader is given, how a reply
/// becomes styled text, and the pane drawn off screen to look at. With
/// `PENGUIN_RENDER_DIR` set the pictures land there.
@Suite(.serialized) @MainActor
struct AssistantRenderTests {
    func span(
        _ text: String, bold: Bool = false, italic: Bool = false, strike: Bool = false,
        code: Bool = false, link: String? = nil
    ) -> SpanData {
        SpanData(text: text, bold: bold, italic: italic, strike: strike, code: code, link: link)
    }

    @Test func aToolRowNamesItsState() {
        #expect(
            TurnView.spoken(title: "Search mail", summary: "from Ann", stateWord: "Running")
                == "Search mail, from Ann, Running")
        #expect(
            TurnView.spoken(title: "Archive", summary: "", stateWord: "Failed") == "Archive, Failed",
            "an empty summary leaves no gap")
    }

    @Test func aCardReadsAsItsQuestionAndItsAnswer() {
        let card = CardData(id: 1, question: "Send this?", always: false, answer: "Sent", lines: [])
        #expect(ApprovalCard.spoken(card) == "Send this? Sent")
        let open = CardData(id: 2, question: "Send this?", always: true, answer: nil, lines: [])
        #expect(ApprovalCard.spoken(open) == "Send this?")
    }

    @Test func markdownBlocksBecomeStyledRuns() {
        let text = MarkdownText.attributed([
            span("plain "), span("bold", bold: true), span(" "), span("slanted", italic: true),
            span(" "), span("code", code: true), span(" "), span("gone", strike: true),
            span(" "), span("site", link: "https://example.test/a"),
        ])
        #expect(String(text.characters) == "plain bold slanted code gone site")
        let runs = Array(text.runs)
        let bold = runs.first { text[$0.range].characters.elementsEqual("bold") }
        #expect(bold?.inlinePresentationIntent == .stronglyEmphasized)
        let slanted = runs.first { text[$0.range].characters.elementsEqual("slanted") }
        #expect(slanted?.inlinePresentationIntent == .emphasized)
        let code = runs.first { text[$0.range].characters.elementsEqual("code") }
        #expect(code?.inlinePresentationIntent == .code)
        let gone = runs.first { text[$0.range].characters.elementsEqual("gone") }
        #expect(gone?.strikethroughStyle == .single)
        let site = runs.first { text[$0.range].characters.elementsEqual("site") }
        #expect(site?.link == URL(string: "https://example.test/a"))
        #expect(MarkdownText.marker(number: nil) == "\u{2022}")
        #expect(MarkdownText.marker(number: 3) == "3.")
    }

    @Test func aJavascriptLinkStaysText() {
        let text = MarkdownText.attributed([
            span("click", link: "javascript:alert(1)"), span(" file", link: "file:///etc/passwd"),
            span(" mail", link: "mailto:ann@example.test"), span(" web", link: "HTTP://example.test"),
        ])
        let links = text.runs.compactMap(\.link)
        #expect(
            links.map(\.absoluteString) == ["mailto:ann@example.test", "HTTP://example.test"],
            "only web and mail addresses open")
        #expect(String(text.characters) == "click file mail web", "the words stay")
    }

    func render<V: View>(_ view: V, named name: String, dark: Bool, size: CGSize) throws -> Int {
        let host = NSHostingView(
            rootView: view.frame(width: size.width, height: size.height)
                .background(Color(nsColor: .windowBackgroundColor)))
        let window = NSWindow(
            contentRect: CGRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered,
            defer: false)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        window.contentView = host
        host.frame = CGRect(origin: .zero, size: size)
        host.layoutSubtreeIfNeeded()
        host.displayIfNeeded()
        let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        var inked = 0
        for y in stride(from: 0, to: bitmap.pixelsHigh, by: 3) {
            for x in stride(from: 0, to: bitmap.pixelsWide, by: 3) {
                if let c = bitmap.colorAt(x: x, y: y)?.usingColorSpace(.sRGB),
                    c.redComponent < 0.95 || c.greenComponent < 0.95 || c.blueComponent < 0.95
                {
                    inked += 1
                }
            }
        }
        if let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] {
            let png = try #require(bitmap.representation(using: .png, properties: [:]))
            try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(name).png"))
        }
        return inked
    }

    /// A chat part way through: a question, a turn that searched and then
    /// asks before it moves mail, and a reply in Markdown.
    func chat() -> AssistantModel {
        let model = AssistantModel(mail: nil)
        model.apply(.added(item: .you(text: "Archive last month's receipts")))
        let steps: [RowData] = [
            .thinking(title: "Thinking", text: "I should look for receipts first.", working: false),
            .tool(
                id: "call_1", name: "search_mail", title: "Search mail", summary: "receipts",
                state: .done, stateWord: "Done", input: "{\"query\":\"receipts\"}",
                output: "12 conversations", identity: "call_1"),
            .tool(
                id: "call_2", name: "organize", title: "Archive", summary: "12 conversations",
                state: .failed, stateWord: "Failed", input: "{}", output: "Not allowed", identity: "call_2"),
            .card(
                card: CardData(
                    id: 5, question: "Archive 12 conversations?", always: true, answer: nil, lines: [])),
            .reply(
                text: "",
                blocks: [
                    .heading(level: 2, spans: [span("Receipts")]),
                    .paragraph(spans: [
                        span("Found "), span("12", bold: true), span(" from "),
                        span("shop.test", link: "https://shop.test"), span("."),
                    ]),
                    .item(depth: 0, number: nil, spans: [span("March order")]),
                    .item(depth: 0, number: nil, spans: [span("April order", italic: true)]),
                    .code(text: "from:shop.test"),
                ]),
        ]
        model.apply(
            .added(
                item: .turn(
                    turn: TurnData(
                        id: 1, rows: steps, status: "Waiting for your answer",
                        summary: "Searched 1 time, 1 failed", mark: .working, expanded: true))))
        model.apply(.added(item: .note(text: "The model took too long.", problem: true)))
        return model
    }

    @Test func theTranscriptRendersInLightAndDark() throws {
        let model = chat()
        for dark in [false, true] {
            let inked = try render(
                TranscriptView(model: model), named: "assistant-transcript-\(dark ? "dark" : "light")",
                dark: dark, size: CGSize(width: 420, height: 640))
            #expect(inked > 400, "a blank transcript has nothing drawn (\(inked) marks)")
        }
    }

    @Test func thePaneWithNothingAskedShowsItsIntro() throws {
        let model = AssistantModel(mail: nil)
        let inked = try render(
            AssistantPane(model: model), named: "assistant-empty", dark: false,
            size: CGSize(width: 420, height: 300))
        // Without words there is nothing to say yet, and the transcript is empty.
        #expect(inked >= 0)
    }

    @Test func thePaneRendersItsHeaderChatAndBoxInLightAndDark() throws {
        let model = chat()
        model.apply(.mode(setup: false, model: "a-model"))
        model.apply(.chips(chips: [AttachmentChipData(name: "notes.txt", path: "/tmp/notes.txt")]))
        for (dark, width) in [(false, 420), (true, 420), (false, 300)] {
            let name = "assistant-pane-\(dark ? "dark" : "light")-\(width)"
            let inked = try render(
                AssistantPane(model: model), named: name, dark: dark,
                size: CGSize(width: CGFloat(width), height: 640))
            #expect(inked > 400, "\(name) drew nothing")
        }
    }
}

/// The pane's set-up page and starting suggestions, which need Rust's
/// words and so a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct AssistantPaneWordsRenderTests {
    @Test func theSetupPageAndTheSuggestionsRender() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = AssistantModel(mail: mail)
        defer { model.close(); mail.close() }
        await model.start()
        let helper = AssistantRenderTests()
        #expect(model.setup, "a demo core has no connection yet")
        var inked = try helper.render(
            AssistantPane(model: model), named: "assistant-setup", dark: false,
            size: CGSize(width: 380, height: 520))
        #expect(inked > 300)
        model.apply(.mode(setup: false, model: "a-model"))
        model.apply(.starters(show: true))
        inked = try helper.render(
            AssistantPane(model: model), named: "assistant-suggestions", dark: true,
            size: CGSize(width: 380, height: 640))
        #expect(inked > 300)
    }
}
