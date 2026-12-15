import Foundation
import SwiftUI

/// What a picture in the body names, so it goes out as the same picture
/// after the writer edited the words around it.
struct PictureAttribute: AttributedStringKey {
    typealias Value = String
    static let name = "penguinMail.picture"
    static let inheritedByAddedText = false
}

/// The editor's `AttributedString` and the HTML the core reads and writes.
///
/// Swift writes and reads one small subset: bold, italic, strikethrough, code, links, pictures, bulleted and numbered lists and
/// quotes. Rust's `RichBody::from_html` and `to_html` are the judge of
/// what a body is, on save and send; this only carries it across.
///
/// The editor holds a list item or a quote as a line with its marker in the
/// text, "• " or "1. " and "> " ahead of it, so the writer sees and edits
/// the marker as they would in a plain text mail.
public enum RichTextBridge {
    /// The character styles of a run of text.
    struct Style: Equatable {
        var bold = false
        var italic = false
        var strike = false
        var code = false
        var link: URL?
        var picture: String?
    }

    // MARK: Writing

    /// The body as the HTML subset.
    public static func html(from text: AttributedString) -> String {
        let context = EnvironmentValues().fontResolutionContext
        var lines: [[(Character, Style)]] = [[]]
        for run in text.runs {
            let style = style(of: run, in: context)
            for character in text[run.range].characters {
                if character == "\n" {
                    lines.append([])
                } else {
                    lines[lines.count - 1].append((character, style))
                }
            }
        }
        return HTMLWriter.write(lines.map(HTMLWriter.classify))
    }

    static func style(of run: AttributedString.Runs.Run, in context: Font.Context) -> Style {
        let flags = flags(font: run.font, intent: run.inlinePresentationIntent, in: context)
        return Style(
            bold: flags.bold, italic: flags.italic,
            strike: run.strikethroughStyle != nil,
            code: flags.code, link: run.link, picture: run[PictureAttribute.self])
    }

    /// Whether a run is bold, as the editor's font or the markup says.
    public static func isBold(_ run: AttributedString.Runs.Run) -> Bool {
        style(of: run, in: EnvironmentValues().fontResolutionContext).bold
    }

    /// A font is what the editor draws and Cmd-B changes, so when a run
    /// has one it decides; a run with none falls back to its markup.
    static func flags(
        font: Font?, intent: InlinePresentationIntent?, in context: Font.Context
    ) -> (bold: Bool, italic: Bool, code: Bool) {
        if let font {
            let resolved = font.resolve(in: context)
            return (resolved.isBold, resolved.isItalic, resolved.isMonospaced)
        }
        guard let intent else { return (false, false, false) }
        return (
            intent.contains(.stronglyEmphasized), intent.contains(.emphasized), intent.contains(.code)
        )
    }

    /// The font that carries these styles, or none for plain text.
    static func font(bold: Bool, italic: Bool, code: Bool) -> Font? {
        guard bold || italic || code else { return nil }
        var font = code ? Font.system(.body, design: .monospaced) : Font.body
        if bold { font = font.bold() }
        if italic { font = font.italic() }
        return font
    }

    // MARK: Reading

    /// The HTML as the editor shows it.
    public static func attributed(fromHTML html: String) -> AttributedString {
        var reader = HTMLReader()
        reader.read(html)
        return reader.out
    }

    /// The words of the HTML, with the markers the editor would show.
    public static func plain(fromHTML html: String) -> String {
        String(attributed(fromHTML: html).characters)
    }

    static func container(for style: Style) -> AttributeContainer {
        var container = AttributeContainer()
        if let font = font(bold: style.bold, italic: style.italic, code: style.code) {
            container.font = font
        }
        if style.strike { container.strikethroughStyle = .single }
        if let link = style.link { container.link = link }
        if let picture = style.picture { container[PictureAttribute.self] = picture }
        return container
    }
}

// MARK: - Writer

/// The kind of line the editor holds.
enum LineKind: Equatable {
    case text, bullet, numbered
}

struct Classified {
    var depth: Int
    var kind: LineKind
    var pieces: [(Character, RichTextBridge.Style)]
    /// What a numbered line's marker says, and the marker itself.
    var number: Int?
    var marker: [(Character, RichTextBridge.Style)] = []
    var isBlank: Bool {
        kind == .text && pieces.allSatisfy { $0.0.isWhitespace }
    }
}

enum HTMLWriter {
    /// Reads the quote and list markers off the front of a line.
    static func classify(_ line: [(Character, RichTextBridge.Style)]) -> Classified {
        var rest = line[...]
        var depth = 0
        while rest.first?.0 == ">" {
            rest = rest.dropFirst()
            if rest.first?.0 == " " { rest = rest.dropFirst() }
            depth += 1
        }
        let text = rest.prefix(8).map(\.0)
        var kind = LineKind.text
        var number: Int?
        var marker: [(Character, RichTextBridge.Style)] = []
        if text.count >= 2, ["•", "-", "*"].contains(text[0]), text[1] == " " {
            kind = .bullet
            rest = rest.dropFirst(2)
        } else {
            let digits = text.prefix { $0.isASCII && $0.isNumber }
            if (1...3).contains(digits.count), text.count > digits.count + 1,
                text[digits.count] == "." || text[digits.count] == ")",
                text[digits.count + 1] == " "
            {
                kind = .numbered
                number = Int(String(digits))
                marker = Array(rest.prefix(digits.count + 2))
                rest = rest.dropFirst(digits.count + 2)
            }
        }
        return Classified(depth: depth, kind: kind, pieces: Array(rest), number: number, marker: marker)
    }

    /// Rust's lists carry no start number, so `<ol>` always counts from 1.
    /// A numbered line is an item only when it starts a list at 1 or
    /// follows the item before it at the same depth with the next number;
    /// any other ("3. Foo" on its own) stays text, marker and all, so the
    /// recipient reads the number that was typed.
    static func numbering(_ lines: [Classified]) -> [Classified] {
        var out: [Classified] = []
        for var line in lines {
            if line.kind == .numbered, let number = line.number {
                let previous = out.last
                let follows =
                    previous?.kind == .numbered && previous?.depth == line.depth
                    && previous?.number.map { $0 + 1 } == number
                if number != 1 && !follows {
                    line.kind = .text
                    line.pieces = line.marker + line.pieces
                    line.marker = []
                    line.number = nil
                }
            }
            out.append(line)
        }
        return out
    }

    private enum Open { case paragraph, bullets, numbers }

    static func write(_ lines: [Classified]) -> String {
        var out = ""
        var depth = 0
        var open: Open?
        func close() {
            switch open {
            case .paragraph: out += "</p>"
            case .bullets: out += "</ul>"
            case .numbers: out += "</ol>"
            case nil: break
            }
            open = nil
        }
        for line in numbering(lines) {
            if line.isBlank {
                close()
                continue
            }
            while depth > line.depth {
                close()
                out += "</blockquote>"
                depth -= 1
            }
            while depth < line.depth {
                close()
                out += "<blockquote>"
                depth += 1
            }
            let inline = inline(line.pieces)
            switch line.kind {
            case .text:
                if open == .paragraph {
                    out += "<br />"
                } else {
                    close()
                    out += "<p>"
                    open = .paragraph
                }
                out += inline
            case .bullet, .numbered:
                let wanted: Open = line.kind == .bullet ? .bullets : .numbers
                if open != wanted {
                    close()
                    out += wanted == .bullets ? "<ul>" : "<ol>"
                    open = wanted
                }
                out += "<li>\(inline)</li>"
            }
        }
        close()
        while depth > 0 {
            out += "</blockquote>"
            depth -= 1
        }
        return out
    }

    /// Runs of one style, each wrapped in its tags, innermost first: code,
    /// bold, italic, strikethrough, link.
    static func inline(_ pieces: [(Character, RichTextBridge.Style)]) -> String {
        var out = ""
        var index = 0
        while index < pieces.count {
            let style = pieces[index].1
            var end = index
            var text = ""
            while end < pieces.count, pieces[end].1 == style {
                text.append(pieces[end].0)
                end += 1
            }
            index = end
            if let source = style.picture {
                var alt = text
                if alt.hasPrefix("[") { alt.removeFirst() }
                if alt.hasSuffix("]") { alt.removeLast() }
                out += "<img src=\"\(escape(source))\" alt=\"\(escape(alt))\" />"
                continue
            }
            var html = escape(text)
            if style.code { html = "<code>\(html)</code>" }
            if style.bold { html = "<strong>\(html)</strong>" }
            if style.italic { html = "<em>\(html)</em>" }
            if style.strike { html = "<del>\(html)</del>" }
            if let link = style.link { html = "<a href=\"\(escape(link.absoluteString))\">\(html)</a>" }
            out += html
        }
        return out
    }

    static func escape(_ text: String) -> String {
        text.replacingOccurrences(of: "&", with: "&amp;")
            .replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;")
            .replacingOccurrences(of: "\"", with: "&quot;")
    }
}

// MARK: - Reader

/// Reads the HTML Rust writes, and the little more Gmail's own composer
/// adds, into the editor's lines. Markup it does not know keeps its words.
struct HTMLReader {
    var out = AttributedString()

    private enum Block { case paragraph, item }
    private struct List { var ordered: Bool; var count = 0 }

    private var style = RichTextBridge.Style()
    private var quote = 0
    private var lists: [List] = []
    private var headings = 0
    private var inPre = false
    private var skipping: String?
    private var links: [URL?] = []

    /// A block started and has written nothing yet.
    private var pending: (separator: String, block: Block)?
    private var blockOpen = false
    private var lastWasItem = false

    mutating func read(_ html: String) {
        var index = html.startIndex
        while index < html.endIndex {
            if html[index] == "<" {
                if html[index...].hasPrefix("<!--") {
                    let end = html.range(of: "-->", range: index..<html.endIndex)?.upperBound
                    index = end ?? html.endIndex
                    continue
                }
                guard let close = Self.endOfTag(in: html, from: index) else {
                    text(String(html[index...]))
                    return
                }
                tag(String(html[html.index(after: index)..<close]))
                index = html.index(after: close)
            } else {
                let next = html[index...].firstIndex(of: "<") ?? html.endIndex
                text(Self.decode(String(html[index..<next])))
                index = next
            }
        }
    }

    /// The `>` that ends the tag starting at `start`, past any quoted `>`.
    private static func endOfTag(in html: String, from start: String.Index) -> String.Index? {
        var quote: Character?
        var index = html.index(after: start)
        while index < html.endIndex {
            let c = html[index]
            if let open = quote {
                if c == open { quote = nil }
            } else if c == "\"" || c == "'" {
                quote = c
            } else if c == ">" {
                return index
            }
            index = html.index(after: index)
        }
        return nil
    }

    private mutating func tag(_ raw: String) {
        var body = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let closing = body.hasPrefix("/")
        if closing { body.removeFirst() }
        if body.hasSuffix("/") { body.removeLast() }
        let name = String(body.prefix { !$0.isWhitespace && $0 != "/" }).lowercased()
        let attributes = Self.attributes(of: body.dropFirst(name.count))
        if let skipped = skipping {
            if closing && name == skipped { skipping = nil }
            return
        }
        switch name {
        case "style", "script", "head", "title":
            if !closing { skipping = name }
        case "p", "div", "tr":
            closing ? endBlock() : startBlock(.paragraph)
        case "h1", "h2", "h3":
            if closing {
                headings = max(0, headings - 1)
                endBlock()
            } else {
                startBlock(.paragraph)
                headings += 1
            }
        case "pre":
            if closing {
                inPre = false
                endBlock()
            } else {
                startBlock(.paragraph)
                inPre = true
            }
        case "ul", "ol":
            if closing {
                _ = lists.popLast()
                endBlock()
            } else {
                endBlock()
                lastWasItem = false
                lists.append(List(ordered: name == "ol"))
            }
        case "li":
            if closing {
                endBlock()
            } else {
                startBlock(.item)
            }
        case "blockquote":
            endBlock()
            quote = max(0, quote + (closing ? -1 : 1))
        case "br":
            lineBreak()
        case "img":
            picture(source: attributes["src"] ?? "", alt: attributes["alt"] ?? "")
        case "strong", "b": style.bold = !closing
        case "em", "i": style.italic = !closing
        case "del", "s", "strike": style.strike = !closing
        case "code": style.code = !closing
        case "a":
            if closing {
                style.link = links.popLast() ?? nil
            } else {
                links.append(style.link)
                style.link = attributes["href"].flatMap { URL(string: $0) } ?? style.link
            }
        default:
            break
        }
    }

    private mutating func startBlock(_ block: Block) {
        let separator = out.characters.isEmpty ? "" : (block == .item && lastWasItem ? "\n" : "\n\n")
        pending = (separator, block)
        blockOpen = true
    }

    private mutating func endBlock() {
        pending = nil
        blockOpen = false
    }

    /// Writes the separator and markers a block owes before its first words.
    private mutating func begin() {
        if !blockOpen { startBlock(.paragraph) }
        guard let (separator, block) = pending else { return }
        pending = nil
        var lead = separator + String(repeating: "> ", count: quote)
        if block == .item {
            if let last = lists.indices.last {
                lists[last].count += 1
                lead += lists[last].ordered ? "\(lists[last].count). " : "• "
            } else {
                lead += "• "
            }
        }
        lastWasItem = block == .item
        out.append(AttributedString(lead))
    }

    private mutating func lineBreak() {
        guard blockOpen, pending == nil else { return }
        out.append(AttributedString("\n" + String(repeating: "> ", count: quote)))
    }

    private mutating func picture(source: String, alt: String) {
        begin()
        var shown = style
        shown.picture = source
        shown.bold = false
        shown.italic = false
        out.append(AttributedString("[\(alt)]", attributes: RichTextBridge.container(for: shown)))
    }

    private mutating func text(_ raw: String) {
        if skipping != nil { return }
        var words = raw
        if !inPre {
            words = words.split(omittingEmptySubsequences: false, whereSeparator: \.isWhitespace)
                .map { $0.isEmpty ? "" : String($0) }
                .joined(separator: " ")
            // A run of white space is one space; the first of a block is none.
            if pending != nil || !blockOpen || out.characters.last == "\n" {
                words = String(words.drop { $0 == " " })
            }
        }
        if words.isEmpty { return }
        begin()
        var shown = style
        if headings > 0 { shown.bold = true }
        if inPre { shown.code = true }
        out.append(AttributedString(words, attributes: RichTextBridge.container(for: shown)))
    }

    private static func attributes(of text: Substring) -> [String: String] {
        var found: [String: String] = [:]
        var index = text.startIndex
        while index < text.endIndex {
            while index < text.endIndex, text[index].isWhitespace { index = text.index(after: index) }
            let start = index
            while index < text.endIndex, text[index] != "=", !text[index].isWhitespace {
                index = text.index(after: index)
            }
            let name = text[start..<index].lowercased()
            guard index < text.endIndex, text[index] == "=" else {
                if !name.isEmpty { found[name] = "" }
                continue
            }
            index = text.index(after: index)
            var value = ""
            if index < text.endIndex, text[index] == "\"" || text[index] == "'" {
                let open = text[index]
                index = text.index(after: index)
                let from = index
                while index < text.endIndex, text[index] != open { index = text.index(after: index) }
                value = String(text[from..<index])
                if index < text.endIndex { index = text.index(after: index) }
            } else {
                let from = index
                while index < text.endIndex, !text[index].isWhitespace { index = text.index(after: index) }
                value = String(text[from..<index])
            }
            if !name.isEmpty { found[name] = decode(value) }
        }
        return found
    }

    /// The characters an HTML entity stands for.
    static func decode(_ text: String) -> String {
        guard text.contains("&") else { return text }
        var out = ""
        var index = text.startIndex
        while index < text.endIndex {
            guard text[index] == "&", let semicolon = text[index...].prefix(12).firstIndex(of: ";") else {
                out.append(text[index])
                index = text.index(after: index)
                continue
            }
            let name = text[text.index(after: index)..<semicolon]
            let named: [String: String] = [
                "amp": "&", "lt": "<", "gt": ">", "quot": "\"", "apos": "'", "nbsp": " ",
            ]
            var replacement = named[String(name)]
            if replacement == nil, name.hasPrefix("#") {
                let digits = name.dropFirst()
                let code =
                    digits.hasPrefix("x") || digits.hasPrefix("X")
                    ? UInt32(digits.dropFirst(), radix: 16) : UInt32(digits)
                replacement = code.flatMap(Unicode.Scalar.init).map { String(Character($0)) }
            }
            if let replacement {
                out += replacement
                index = text.index(after: semicolon)
            } else {
                out.append("&")
                index = text.index(after: index)
            }
        }
        return out
    }
}
