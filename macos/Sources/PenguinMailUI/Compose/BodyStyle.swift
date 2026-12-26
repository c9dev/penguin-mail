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
    /// The looks the writer chose, kept as Rust names them so that reading
    /// the lines back never guesses from a drawn font or color.
    static let face = NSAttributedString.Key("penguinMail.face")
    static let size = NSAttributedString.Key("penguinMail.size")
    /// `#rrggbb`.
    static let color = NSAttributedString.Key("penguinMail.color")
    static let highlight = NSAttributedString.Key("penguinMail.highlight")
    /// On every character of a line, how it sits across the width.
    static let align = NSAttributedString.Key("penguinMail.align")
    /// On every character of a table row, its `BodyTable` as Rust gave it.
    static let table = NSAttributedString.Key("penguinMail.table")
}

extension BodyFont {
    /// How a font is kept in the characters.
    var key: String {
        switch self {
        case .arial: "arial"
        case .georgia: "georgia"
        case .times: "times"
        case .verdana: "verdana"
        case .courier: "courier"
        }
    }

    init?(key: String) {
        guard let found = [BodyFont.arial, .georgia, .times, .verdana, .courier].first(where: { $0.key == key })
        else { return nil }
        self = found
    }

    /// The family the Mac draws it with; every Mac has these five.
    var family: String {
        switch self {
        case .arial: "Arial"
        case .georgia: "Georgia"
        case .times: "Times New Roman"
        case .verdana: "Verdana"
        case .courier: "Courier New"
        }
    }
}

extension BodyAlign {
    var key: String {
        switch self {
        case .left: "left"
        case .center: "center"
        case .right: "right"
        case .justify: "justify"
        }
    }

    init?(key: String) {
        switch key {
        case "center": self = .center
        case "right": self = .right
        case "justify": self = .justify
        case "left": self = .left
        default: return nil
        }
    }

    var textAlignment: NSTextAlignment {
        switch self {
        case .left: .natural
        case .center: .center
        case .right: .right
        case .justify: .justified
        }
    }
}

extension NSColor {
    /// The color `#rrggbb` names.
    convenience init?(hex: String) {
        guard hex.hasPrefix("#"), hex.count == 7, let value = UInt32(hex.dropFirst(), radix: 16)
        else { return nil }
        self.init(
            srgbRed: CGFloat((value >> 16) & 0xff) / 255, green: CGFloat((value >> 8) & 0xff) / 255,
            blue: CGFloat(value & 0xff) / 255, alpha: 1)
    }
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
        case .tableRow: "table"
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
        case "table": self = .tableRow
        default: self = .paragraph
        }
    }

    var isItem: Bool { self == .bullet || self == .numbered }
}

/// How the body looks: Rust says what a line is, this says how it is drawn.
enum BodyStyle {
    static let size = NSFont.systemFontSize

    static func font(
        kind: BodyKind, bold: Bool, italic: Bool, code: Bool, face: BodyFont? = nil,
        points: UInt8? = nil
    ) -> NSFont {
        var size = points.map { CGFloat($0) } ?? Self.size
        var bold = bold
        switch kind {
        case .heading(let level) where points == nil:
            size *= level == 1 ? 1.6 : (level == 2 ? 1.35 : 1.15)
            bold = true
        case .heading:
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
            : face.flatMap { NSFont(name: $0.family, size: size) } ?? NSFont.systemFont(ofSize: size)
        guard !traits.isEmpty else { return base }
        return NSFont(descriptor: base.fontDescriptor.withSymbolicTraits(traits), size: size) ?? base
    }

    /// The styles a font carries.
    static func traits(of font: NSFont) -> (bold: Bool, italic: Bool, monospaced: Bool) {
        let traits = font.fontDescriptor.symbolicTraits
        return (traits.contains(.bold), traits.contains(.italic), traits.contains(.monoSpace))
    }

    static func paragraph(kind: BodyKind, quote: Int, align: BodyAlign? = nil) -> NSParagraphStyle {
        let style = NSMutableParagraphStyle()
        style.alignment = align?.textAlignment ?? .natural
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
    static func line(
        kind: BodyKind, quote: Int, align: BodyAlign? = nil, table: BodyTable? = nil
    ) -> [NSAttributedString.Key: Any] {
        var attributes: [NSAttributedString.Key: Any] = [
            BodyKey.kind: kind.name,
            BodyKey.quote: quote,
            .paragraphStyle: paragraph(kind: kind, quote: quote, align: align),
            .foregroundColor: quote > 0 ? NSColor.secondaryLabelColor : NSColor.labelColor,
        ]
        if let align, align != .left { attributes[BodyKey.align] = align.key }
        // A row made a paragraph or a list line is a row no more.
        if kind == .tableRow { attributes[BodyKey.table] = table }
        return attributes
    }

    /// `attributes` with the writer's looks set: face, size, colors and
    /// underline, drawn and kept. Bold, italic and code stay as the font
    /// already has them.
    static func looks(
        _ attributes: [NSAttributedString.Key: Any], face: BodyFont?, points: UInt8?,
        color: String?, highlight: String?, underline: Bool
    ) -> [NSAttributedString.Key: Any] {
        var out = attributes
        out[BodyKey.face] = face?.key
        out[BodyKey.size] = points.map { Int($0) }
        out[BodyKey.color] = color
        out[BodyKey.highlight] = highlight
        out[.underlineStyle] = underline ? NSUnderlineStyle.single.rawValue : nil
        let quote = attributes[BodyKey.quote] as? Int ?? 0
        out[.foregroundColor] =
            color.flatMap(NSColor.init(hex:))
            ?? (quote > 0 ? NSColor.secondaryLabelColor : NSColor.labelColor)
        out[.backgroundColor] = highlight.flatMap(NSColor.init(hex:))
        if let font = attributes[.font] as? NSFont {
            let kind = (attributes[BodyKey.kind] as? String).map(BodyKind.init(name:)) ?? .paragraph
            let traits = traits(of: font)
            out[.font] = self.font(
                kind: kind, bold: traits.bold && !kind.isHeading, italic: traits.italic,
                code: traits.monospaced && kind != .code && face == nil, face: face, points: points)
        }
        return out
    }

    static func span(
        _ span: BodySpan, kind: BodyKind, quote: Int, align: BodyAlign? = nil,
        table: BodyTable? = nil, image: NSImage? = nil
    ) -> NSAttributedString {
        var attributes = line(kind: kind, quote: quote, align: align, table: table)
        attributes[.font] = font(
            kind: kind, bold: span.bold, italic: span.italic, code: span.code, face: span.font,
            points: span.size)
        if span.strike { attributes[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
        if span.image == nil {
            attributes[BodyKey.face] = span.font?.key
            attributes[BodyKey.size] = span.size.map { Int($0) }
            attributes[BodyKey.color] = span.color
            attributes[BodyKey.highlight] = span.highlight
            if span.underline { attributes[.underlineStyle] = NSUnderlineStyle.single.rawValue }
            if let color = span.color.flatMap(NSColor.init(hex:)) { attributes[.foregroundColor] = color }
            if let highlight = span.highlight.flatMap(NSColor.init(hex:)) {
                attributes[.backgroundColor] = highlight
            }
        }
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

    static func marker(for kind: BodyKind, number: Int, quote: Int, align: BodyAlign? = nil) -> NSAttributedString {
        var attributes = line(kind: kind, quote: quote, align: align)
        attributes[.font] = font(kind: kind, bold: false, italic: false, code: false)
        attributes[BodyKey.marker] = true
        return NSAttributedString(
            string: kind == .bullet ? "• " : "\(number). ", attributes: attributes)
    }
}
