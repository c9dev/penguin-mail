import AppKit
import PenguinMailFFI

/// What the body's characters carry besides a font and a link: the kind of
/// line they are on, how deep it is quoted, whether they are the "• " or
/// "1. " in front of an item, and the picture a run stands for.
enum BodyKey {
    /// On every character of a line, its newline included.
    static let kind = NSAttributedString.Key("penguinMail.kind")
    static let quote = NSAttributedString.Key("penguinMail.quote")
    /// On the marker of a list item, which the words do not include.
    static let marker = NSAttributedString.Key("penguinMail.marker")
    /// A picture's source, such as `cid:` and a name, on the run that shows it.
    static let picture = NSAttributedString.Key("penguinMail.picture")
    /// The words a picture is called by, on the picture drawn as an image.
    static let alt = NSAttributedString.Key("penguinMail.alt")
}

extension BodyKind {
    /// How a line's kind is kept in its characters.
    var name: String {
        switch self {
        case .paragraph: "p"
        case .heading(let level): "h\(level)"
        case .bullet: "bullet"
        case .numbered: "numbered"
        case .code: "code"
        }
    }

    init(name: String) {
        switch name {
        case "h1": self = .heading(level: 1)
        case "h2": self = .heading(level: 2)
        case "h3": self = .heading(level: 3)
        case "bullet": self = .bullet
        case "numbered": self = .numbered
        case "code": self = .code
        default: self = .paragraph
        }
    }

    var isItem: Bool { self == .bullet || self == .numbered }
}

/// How the body looks: Rust says what a line is, this says how it is drawn.
enum BodyStyle {
    static let size = NSFont.systemFontSize

    static func font(kind: BodyKind, bold: Bool, italic: Bool, code: Bool) -> NSFont {
        var size = Self.size
        var bold = bold
        switch kind {
        case .heading(let level):
            size *= level == 1 ? 1.6 : (level == 2 ? 1.35 : 1.15)
            bold = true
        case .code:
            size *= 0.95
        default:
            break
        }
        var traits: NSFontDescriptor.SymbolicTraits = []
        if bold { traits.insert(.bold) }
        if italic { traits.insert(.italic) }
        let monospaced = code || kind == .code
        let base =
            monospaced
            ? NSFont.monospacedSystemFont(ofSize: size, weight: .regular)
            : NSFont.systemFont(ofSize: size)
        guard !traits.isEmpty else { return base }
        return NSFont(descriptor: base.fontDescriptor.withSymbolicTraits(traits), size: size) ?? base
    }

    /// The styles a font carries.
    static func traits(of font: NSFont) -> (bold: Bool, italic: Bool, monospaced: Bool) {
        let traits = font.fontDescriptor.symbolicTraits
        return (traits.contains(.bold), traits.contains(.italic), traits.contains(.monoSpace))
    }

    static func paragraph(kind: BodyKind, quote: Int) -> NSParagraphStyle {
        let style = NSMutableParagraphStyle()
        let indent = CGFloat(quote) * 16
        style.firstLineHeadIndent = indent
        style.headIndent = indent + (kind.isItem ? 14 : 0)
        style.paragraphSpacing = 0
        return style
    }

    /// What the writer's next characters carry in an empty body.
    static var typing: [NSAttributedString.Key: Any] {
        var attributes = line(kind: .paragraph, quote: 0)
        attributes[.font] = font(kind: .paragraph, bold: false, italic: false, code: false)
        return attributes
    }

    /// What Markdown source looks like: one monospaced run of words.
    static var source: [NSAttributedString.Key: Any] {
        [
            .font: NSFont.monospacedSystemFont(ofSize: size, weight: .regular),
            .foregroundColor: NSColor.labelColor,
        ]
    }

    /// What every character of a line carries.
    static func line(kind: BodyKind, quote: Int) -> [NSAttributedString.Key: Any] {
        [
            BodyKey.kind: kind.name,
            BodyKey.quote: quote,
            .paragraphStyle: paragraph(kind: kind, quote: quote),
            .foregroundColor: quote > 0 ? NSColor.secondaryLabelColor : NSColor.labelColor,
        ]
    }

    static func span(
        _ span: BodySpan, kind: BodyKind, quote: Int, image: NSImage? = nil
    ) -> NSAttributedString {
        var attributes = line(kind: kind, quote: quote)
        attributes[.font] = font(
            kind: kind, bold: span.bold, italic: span.italic, code: span.code)
        if span.strike { attributes[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
        if let link = span.link, let url = URL(string: link) { attributes[.link] = url }
        if let source = span.image {
            attributes[BodyKey.picture] = source
            if let image {
                return PictureAttachment.drawn(image, source: source, alt: span.text, attributes: attributes)
            }
            // Until the picture is here, or when it never comes, its words.
            attributes[.foregroundColor] = NSColor.controlAccentColor
            return NSAttributedString(string: "[\(span.text)]", attributes: attributes)
        }
        return NSAttributedString(string: span.text, attributes: attributes)
    }

    static func marker(for kind: BodyKind, number: Int, quote: Int) -> NSAttributedString {
        var attributes = line(kind: kind, quote: quote)
        attributes[.font] = font(kind: kind, bold: false, italic: false, code: false)
        attributes[BodyKey.marker] = true
        return NSAttributedString(
            string: kind == .bullet ? "• " : "\(number). ", attributes: attributes)
    }
}
