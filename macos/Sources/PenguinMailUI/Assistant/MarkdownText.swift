import PenguinMailFFI
import SwiftUI

/// A reply's Markdown, already parsed by Rust into blocks, drawn as text.
/// Each block is one `AttributedString`; the styles are the spans' own and
/// a link is only what Rust gave, and only where it is a web or mail
/// address, so a reply cannot make a word open anything else.
struct MarkdownText: View {
    let blocks: [BlockData]

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                BlockView(block: block)
            }
        }
        .textSelection(.enabled)
    }

    /// The text of one run of spans.
    static func attributed(_ spans: [SpanData]) -> AttributedString {
        var out = AttributedString()
        for span in spans {
            var piece = AttributedString(span.text)
            var intents: InlinePresentationIntent = []
            if span.bold { intents.insert(.stronglyEmphasized) }
            if span.italic { intents.insert(.emphasized) }
            if span.code { intents.insert(.code) }
            if !intents.isEmpty { piece.inlinePresentationIntent = intents }
            if span.strike { piece.strikethroughStyle = .single }
            if let link = span.link, let url = safe(link) { piece.link = url }
            out.append(piece)
        }
        return out
    }

    /// The address a link names, when it is one a reply may open.
    static func safe(_ link: String) -> URL? {
        guard let url = URL(string: link), let scheme = url.scheme?.lowercased(),
            ["http", "https", "mailto"].contains(scheme)
        else { return nil }
        return url
    }

    /// The marker before a list entry.
    static func marker(number: UInt64?) -> String {
        number.map { "\($0)." } ?? "\u{2022}"
    }

    private struct BlockView: View {
        let block: BlockData

        var body: some View {
            switch block {
            case .heading(let level, let spans):
                Text(MarkdownText.attributed(spans))
                    .font(level <= 1 ? .title3.bold() : .headline)
                    .accessibilityAddTraits(.isHeader)
            case .paragraph(let spans):
                Text(MarkdownText.attributed(spans))
            case .item(let depth, let number, let spans):
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(MarkdownText.marker(number: number)).foregroundStyle(.secondary)
                    Text(MarkdownText.attributed(spans))
                }
                .padding(.leading, CGFloat(depth) * 16)
            case .quote(let spans):
                Text(MarkdownText.attributed(spans))
                    .foregroundStyle(.secondary)
                    .padding(.leading, 10)
                    .overlay(alignment: .leading) {
                        Rectangle().fill(.quaternary).frame(width: 3)
                    }
            case .code(let text):
                Text(text)
                    .font(.system(.callout, design: .monospaced))
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 6))
            case .rule:
                Divider()
            }
        }
    }
}
