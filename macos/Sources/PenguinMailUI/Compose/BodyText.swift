import AppKit
import PenguinMailFFI

/// The words of the message being written, as the text view holds them.
///
/// Rust says what a body is: its lines, their kinds and their runs
/// (`bodyLines` and `bodyHtml`). This keeps them in an `NSTextStorage`,
/// where each line is a paragraph, a list item has its "• " or "1. " in
/// front of it, and the attributes in `BodyKey` say what the characters
/// stand for. A change to the structure of lines goes through the lines
/// and back, so what is drawn is always what Rust would read.
@MainActor
public final class BodyText: NSObject, NSTextStorageDelegate {
    public let storage = NSTextStorage()
    /// The selection the editor reports, in UTF-16 units of the storage.
    public internal(set) var selection = NSRange(location: 0, length: 0)
    /// The text view showing the storage, if one does. Changes go through
    /// it so that Undo takes them back.
    weak var view: NSTextView? {
        didSet { applySpelling() }
    }
    /// The languages and the kept words this message is checked with.
    var spelling: SpellingForData? {
        didSet { applySpelling() }
    }
    /// Teaches the system's spell checker a word, as Learn Spelling does. A
    /// test leaves the person's own dictionary alone.
    var learnInSystem: (String) -> Void = { NSSpellChecker.shared.learnWord($0) }
    /// Called with a word the writer chose to learn.
    var onLearn: (String) -> Void = { _ in }
    /// Called after a change to the words or their styles, with whether
    /// characters changed or only what is said of them.
    var onChange: (_ characters: Bool) -> Void = { _ in }
    /// Called after the selection moved.
    var onSelection: () -> Void = {}
    /// Called with the place of a picture whose words the writer asked to
    /// change from its menu.
    var onDescribe: (Int) -> Void = { _ in }
    /// The pictures the body can draw, by the source a line names them by.
    var images: [String: NSImage] = [:]
    /// Called with pasted text and what the pasteboard offers, before the
    /// text view pastes it. True when the paste was handled.
    var onPaste: (String, [String]) -> Bool = { _, _ in false }
    /// Called with a picture pasted without words, as PNG data. True when
    /// the picture was put in.
    var onPasteImage: (Data) -> Bool = { _ in false }
    /// Called with files dropped or pasted on the body, before the text view
    /// writes their paths in. True when they went into the message.
    var onFiles: ([URL]) -> Bool = { _ in false }
    /// The start of each line, until characters change.
    private var starts: [Int]?
    private var loading = 0
    private var fixing = false
    /// Whether the body is Markdown source, one monospaced run of text.
    public private(set) var isMarkdown = false

    public init(lines: [BodyLine]) {
        super.init()
        storage.delegate = self
        load(lines)
    }

    /// A body written as Markdown source.
    public convenience init(markdown: String) {
        self.init(lines: [])
        load(markdown: markdown)
    }

    /// Replaces everything with Markdown source in a monospaced font.
    func load(markdown: String) {
        loading += 1
        defer { loading -= 1 }
        isMarkdown = true
        storage.setAttributedString(
            NSAttributedString(string: markdown, attributes: BodyStyle.source))
        selection = NSRange(location: 0, length: 0)
        view?.typingAttributes = BodyStyle.source
        view?.undoManager?.removeAllActions()
    }

    /// What the body holds, written out for Rust: the HTML of its lines, or
    /// the Markdown source.
    func snapshot() -> String {
        isMarkdown ? storage.string : html()
    }

    /// Replaces everything with `lines`, as a new message opens.
    func load(_ lines: [BodyLine]) {
        loading += 1
        defer { loading -= 1 }
        isMarkdown = false
        view?.typingAttributes = BodyStyle.typing
        storage.setAttributedString(Self.attributed(lines, images: images))
        selection = NSRange(location: 0, length: 0)
        view?.undoManager?.removeAllActions()
    }

    /// Points the system's spell checker at this message's languages and
    /// kept words. The checker is shared by the windows, so the language
    /// follows the composer in front: this runs again when the body takes
    /// the focus.
    func applySpelling() {
        guard let view, let spelling else { return }
        SpellSettings.apply(spelling, tag: view.spellCheckerDocumentTag)
    }

    /// The body as the HTML Rust reads.
    public func html() -> String {
        bodyHtml(lines: lines())
    }

    public var string: String { storage.string }

    /// The words of `range`.
    func substring(_ range: NSRange) -> String {
        let clamped = NSRange(
            location: min(range.location, storage.length),
            length: min(range.length, max(0, storage.length - range.location)))
        return (storage.string as NSString).substring(with: clamped)
    }

    nonisolated public func textStorage(
        _ textStorage: NSTextStorage, didProcessEditing editedMask: NSTextStorageEditActions,
        range editedRange: NSRange, changeInLength delta: Int
    ) {
        guard editedMask.contains(.editedCharacters) || editedMask.contains(.editedAttributes) else {
            return
        }
        MainActor.assumeIsolated {
            if editedMask.contains(.editedCharacters) { starts = nil }
            if loading == 0 { onChange(editedMask.contains(.editedCharacters)) }
        }
    }

    // MARK: Lines

    /// The lines as storage text, with each item's marker numbered.
    static func attributed(_ lines: [BodyLine], images: [String: NSImage] = [:]) -> NSAttributedString {
        let out = NSMutableAttributedString()
        var number = 0
        var before: (kind: BodyKind, quote: UInt8)?
        for (index, line) in lines.enumerated() {
            let quote = Int(line.quote)
            if line.kind == .numbered, before?.kind == .numbered, before?.quote == line.quote {
                number += 1
            } else {
                number = 1
            }
            before = (line.kind, line.quote)
            if line.kind.isItem {
                out.append(
                    BodyStyle.marker(for: line.kind, number: number, quote: quote, align: line.align))
            }
            for span in line.spans {
                out.append(
                    BodyStyle.span(
                        span, kind: line.kind, quote: quote, align: line.align, table: line.table,
                        image: span.image.flatMap { images[$0] }))
            }
            if index < lines.count - 1 {
                var attributes = BodyStyle.line(
                    kind: line.kind, quote: quote, align: line.align, table: line.table)
                // Words typed on an empty line take after the character before
                // them, so a heading or a row does not go on there.
                let next = lines[index + 1]
                if line.kind.endsAtReturn, next.kind == .paragraph,
                    !line.spans.isEmpty, next.spans.allSatisfy({ $0.text.isEmpty })
                {
                    attributes = BodyStyle.line(
                        kind: .paragraph, quote: Int(next.quote), align: next.align)
                    attributes[.font] = BodyStyle.font(
                        kind: .paragraph, bold: false, italic: false, code: false)
                }
                out.append(NSAttributedString(string: "\n", attributes: attributes))
            }
        }
        return out
    }

    /// The start of each line, in storage units.
    func lineStarts() -> [Int] {
        // The format menus ask many times for each key.
        if let starts, storage.editedMask.isEmpty { return starts }
        let text = storage.string as NSString
        var starts = [0]
        var at = 0
        while at < text.length {
            let found = text.range(of: "\n", range: NSRange(location: at, length: text.length - at))
            guard found.location != NSNotFound else { break }
            starts.append(found.location + 1)
            at = found.location + 1
        }
        if storage.editedMask.isEmpty { self.starts = starts }
        return starts
    }

    /// How many characters of the line at `start` are its marker.
    func markerLength(at start: Int) -> Int {
        var at = start
        while at < storage.length, storage.attribute(BodyKey.marker, at: at, effectiveRange: nil) != nil {
            at += 1
        }
        return at - start
    }

    /// The kind of the line that starts at `start`, and how deep it is quoted.
    func kind(at start: Int) -> (kind: BodyKind, quote: Int) {
        guard start < storage.length else { return (.paragraph, 0) }
        let name = storage.attribute(BodyKey.kind, at: start, effectiveRange: nil) as? String
        let quote = storage.attribute(BodyKey.quote, at: start, effectiveRange: nil) as? Int
        return (name.map(BodyKind.init(name:)) ?? .paragraph, quote ?? 0)
    }

    /// How the line that starts at `start` sits across the width; none is
    /// left.
    func align(at start: Int) -> BodyAlign? {
        guard start < storage.length else { return nil }
        let key = storage.attribute(BodyKey.align, at: start, effectiveRange: nil) as? String
        return key.flatMap(BodyAlign.init(key:))
    }

    /// The table shape of the row between `start` and `end`. Words typed at
    /// its start may carry none, or the one of the row above, so the last
    /// one counts.
    func table(from start: Int, to end: Int) -> BodyTable? {
        var found: BodyTable?
        storage.enumerateAttribute(BodyKey.table, in: NSRange(location: start, length: end - start)) {
            value, _, _ in
            found = value as? BodyTable ?? found
        }
        return found
    }

    /// What the storage holds, as Rust's lines.
    public func lines() -> [BodyLine] {
        let starts = lineStarts()
        return starts.enumerated().map { index, start in
            let end = index + 1 < starts.count ? starts[index + 1] - 1 : storage.length
            let (kind, quote) = kind(at: start)
            let align = align(at: start)
            let from = start + markerLength(at: start)
            var spans: [BodySpan] = []
            if from < end {
                storage.enumerateAttributes(in: NSRange(location: from, length: end - from)) {
                    attributes, range, _ in
                    var text = (storage.string as NSString).substring(with: range)
                    let traits = (attributes[.font] as? NSFont).map(BodyStyle.traits(of:))
                    let looks = Self.looks(of: attributes)
                    var span = BodySpan(
                        text: text,
                        bold: (traits?.bold ?? false) && !kind.isHeading,
                        italic: traits?.italic ?? false,
                        strike: attributes[.strikethroughStyle] != nil,
                        // Courier New is monospaced and no code.
                        code: (traits?.monospaced ?? false) && kind != .code && looks.face == nil,
                        link: (attributes[.link] as? URL)?.absoluteString
                            ?? (attributes[.link] as? String),
                        image: attributes[BodyKey.picture] as? String,
                        underline: looks.underline && attributes[.link] == nil,
                        color: looks.color, highlight: looks.highlight, font: looks.face,
                        size: looks.points)
                    if span.image != nil {
                        if let alt = attributes[BodyKey.alt] as? String, PictureAttachment.isDrawn(attributes) {
                            text = alt
                        } else {
                            if text.hasPrefix("[") { text.removeFirst() }
                            if text.hasSuffix("]") { text.removeLast() }
                        }
                        span.text = text
                        span.bold = false
                        span.italic = false
                        span.code = false
                        span.underline = false
                        span.color = nil
                        span.highlight = nil
                        span.font = nil
                        span.size = nil
                    }
                    if let last = spans.last, last.image == nil, span.image == nil,
                        Self.sameLook(last, span)
                    {
                        spans[spans.count - 1].text += span.text
                    } else {
                        spans.append(span)
                    }
                }
            }
            return BodyLine(
                kind: kind, quote: UInt8(clamping: quote), spans: spans, align: align,
                table: kind == .tableRow ? table(from: start, to: end) : nil)
        }
    }

    // MARK: Changing the storage

    /// Puts `replacement` where `range` is, through the text view when
    /// there is one so that Undo can take it back.
    func replace(_ range: NSRange, with replacement: NSAttributedString) {
        if let view {
            // A view that takes no keys takes no `insertText` either, and
            // the model puts things in under the preview: a picked picture,
            // a template.
            let took = view.isEditable
            view.isEditable = true
            view.insertText(replacement, replacementRange: range)
            view.isEditable = took
        } else {
            storage.replaceCharacters(in: range, with: replacement)
        }
    }

    /// Types `text` at the cursor, or over the selection, as the writer would.
    public func insertText(_ text: String) {
        var attributes = typing()
        attributes[BodyKey.marker] = nil
        attributes[BodyKey.picture] = nil
        if attributes.isEmpty { attributes = BodyStyle.typing }
        let typed = NSAttributedString(string: text, attributes: attributes)
        let range = selection
        replace(range, with: typed)
        select(NSRange(location: range.location + (text as NSString).length, length: 0))
    }

    /// Puts styled `lines` in place of the selection, as a paste of rich
    /// text would. Gives the range they fill.
    @discardableResult
    func insert(lines: [BodyLine]) -> NSRange {
        let drawn = Self.attributed(lines, images: images)
        let at = selection.location
        replace(selection, with: drawn)
        let range = NSRange(location: at, length: drawn.length)
        select(NSRange(location: NSMaxRange(range), length: 0))
        return range
    }

    /// Draws the pictures that are here in place of their words. A picture
    /// arrives after the body does, and takes the place of its alt text
    /// without being an edit the writer made.
    func showPictures() {
        var found: [(NSRange, BodySpan)] = []
        storage.enumerateAttribute(BodyKey.picture, in: NSRange(location: 0, length: storage.length)) {
            value, range, _ in
            guard let source = value as? String, images[source] != nil,
                storage.attribute(.attachment, at: range.location, effectiveRange: nil) == nil
            else { return }
            let words = (storage.string as NSString).substring(with: range)
            var alt = words
            if alt.hasPrefix("[") { alt.removeFirst() }
            if alt.hasSuffix("]") { alt.removeLast() }
            found.append(
                (
                    range,
                    BodySpan(
                        text: alt, bold: false, italic: false, strike: false, code: false,
                        link: nil, image: source)
                ))
        }
        guard !found.isEmpty else { return }
        loading += 1
        defer { loading -= 1 }
        storage.beginEditing()
        for (range, span) in found.reversed() {
            let (kind, quote) = kind(at: range.location)
            let align = storage.attribute(BodyKey.align, at: range.location, effectiveRange: nil) as? String
            storage.replaceCharacters(
                in: range,
                with: BodyStyle.span(
                    span, kind: kind, quote: quote, align: align.flatMap(BodyAlign.init(key:)),
                    table: storage.attribute(BodyKey.table, at: range.location, effectiveRange: nil)
                        as? BodyTable,
                    image: images[span.image ?? ""]))
        }
        storage.endEditing()
        // The characters moved under any earlier step of Undo.
        view?.undoManager?.removeAllActions()
    }

    /// Puts a picture in at the cursor, or over the selection.
    func insert(picture source: String, alt: String, image: NSImage) {
        images[source] = image
        let span = BodySpan(
            text: alt, bold: false, italic: false, strike: false, code: false, link: nil,
            image: source)
        let starts = lineStarts()
        let line = starts.lastIndex { $0 <= selection.location } ?? 0
        let (kind, quote) = kind(at: starts[line])
        let drawn = BodyStyle.span(
            span, kind: kind.isItem ? .paragraph : kind, quote: quote, align: align(at: starts[line]),
            image: image)
        let at = selection.location
        replace(selection, with: drawn)
        select(NSRange(location: at + drawn.length, length: 0))
    }

    /// The picture drawn at `location`, or just before it as the cursor
    /// stands after one: its place in the storage and the words that
    /// describe it.
    func picture(near location: Int) -> (range: NSRange, alt: String)? {
        for at in [location, location - 1] where at >= 0 && at < storage.length {
            let attributes = storage.attributes(at: at, effectiveRange: nil)
            if PictureAttachment.isDrawn(attributes) {
                return (NSRange(location: at, length: 1), attributes[BodyKey.alt] as? String ?? "")
            }
        }
        return nil
    }

    /// Describe Picture: gives the picture at `range` the words `alt`, which
    /// screen readers read and the message carries as its alt text.
    func describePicture(at range: NSRange, alt: String) {
        guard range.location + range.length <= storage.length else { return }
        var attributes = storage.attributes(at: range.location, effectiveRange: nil)
        guard PictureAttachment.isDrawn(attributes),
            let image = (attributes[.attachment] as? NSTextAttachment)?.image,
            let source = attributes[BodyKey.picture] as? String
        else { return }
        attributes[.attachment] = nil
        replace(range, with: PictureAttachment.drawn(image, source: source, alt: alt, attributes: attributes))
    }

    /// Takes the pictures named `source` out of the lines.
    func remove(picture source: String) {
        var lines = lines()
        var found = false
        for index in lines.indices {
            let before = lines[index].spans.count
            lines[index].spans.removeAll { $0.image == source }
            found = found || lines[index].spans.count != before
        }
        guard found else { return }
        images[source] = nil
        let here = place(of: selection.location)
        redraw(lines, keeping: (here, here))
    }

    /// Takes the lines `range` counts out of the body, through the editor
    /// so Undo puts them back. The caret goes where they were.
    func remove(lines range: Range<Int>) {
        let starts = lineStarts()
        guard !range.isEmpty, range.lowerBound < starts.count else { return }
        if isMarkdown {
            var from = starts[range.lowerBound]
            let to = range.upperBound < starts.count ? starts[range.upperBound] : storage.length
            // Lines that run to the end take the newline before them too.
            if range.upperBound >= starts.count, from > 0 { from -= 1 }
            replace(NSRange(location: from, length: to - from), with: NSAttributedString())
            select(NSRange(location: from, length: 0))
            return
        }
        var kept = lines()
        kept.removeSubrange(range.clamped(to: kept.indices))
        if kept.isEmpty { kept = [BodyLine(kind: .paragraph, quote: 0, spans: [])] }
        let line = max(0, min(range.lowerBound, kept.count) - 1)
        let caret = Place(line: line, offset: Int.max / 2)
        redraw(kept, keeping: (caret, caret), caret: caret)
    }

    /// Moves the selection, in the view when there is one.
    func select(_ range: NSRange) {
        let location = min(max(0, range.location), storage.length)
        let clamped = NSRange(
            location: location, length: min(max(0, range.length), storage.length - location))
        selection = clamped
        view?.setSelectedRange(clamped)
        onSelection()
    }

    /// A line and a place in its words, which survive the lines being drawn
    /// again.
    struct Place {
        var line: Int
        var offset: Int
    }

    func place(of location: Int) -> Place {
        let starts = lineStarts()
        let line = starts.lastIndex { $0 <= location } ?? 0
        let content = starts[line] + markerLength(at: starts[line])
        return Place(line: line, offset: max(0, location - content))
    }

    func location(of place: Place) -> Int {
        let starts = lineStarts()
        let line = min(place.line, starts.count - 1)
        let start = starts[line]
        let end = line + 1 < starts.count ? starts[line + 1] - 1 : storage.length
        return min(start + markerLength(at: start) + place.offset, end)
    }

    /// Draws `lines` in place of everything, with the selection kept on the
    /// same words, or at `caret`.
    func redraw(_ lines: [BodyLine], keeping selection: (Place, Place), caret: Place? = nil) {
        let drawn = Self.attributed(lines, images: images)
        replace(NSRange(location: 0, length: storage.length), with: drawn)
        if let caret {
            let at = location(of: caret)
            select(NSRange(location: at, length: 0))
        } else {
            let from = location(of: selection.0)
            let to = location(of: selection.1)
            select(NSRange(location: from, length: max(0, to - from)))
        }
    }

    /// The indices of the lines the selection touches.
    func touchedLines() -> ClosedRange<Int> {
        let first = place(of: selection.location).line
        let last = place(of: NSMaxRange(selection)).line
        return first...max(first, last)
    }

    /// Changes the lines the selection touches, drawing them again.
    func change(_ edit: (inout BodyLine) -> Void) {
        var lines = lines()
        let ends = (place(of: selection.location), place(of: NSMaxRange(selection)))
        for index in touchedLines() where lines.indices.contains(index) {
            edit(&lines[index])
        }
        redraw(lines, keeping: ends)
    }

    // MARK: Styles

    /// The attributes new text would have where the cursor is.
    private func typing() -> [NSAttributedString.Key: Any] {
        if let view { return view.typingAttributes }
        let at = max(0, min(selection.location, storage.length) - 1)
        return storage.length == 0 ? [:] : storage.attributes(at: at, effectiveRange: nil)
    }

    private func flag(_ style: TextStyle, in attributes: [NSAttributedString.Key: Any]) -> Bool {
        switch style {
        case .strike:
            return (attributes[.strikethroughStyle] as? Int ?? 0) != 0
        case .underline:
            return (attributes[.underlineStyle] as? Int ?? 0) != 0 && attributes[.link] == nil
        case .bold, .italic, .code:
            guard let font = attributes[.font] as? NSFont else { return false }
            let traits = BodyStyle.traits(of: font)
            switch style {
            case .bold: return traits.bold
            case .italic: return traits.italic
            default: return traits.monospaced
            }
        }
    }

    /// Whether every character of the selection has `style`, or the cursor
    /// would type with it.
    public func isActive(_ style: TextStyle) -> Bool {
        guard selection.length > 0 else { return flag(style, in: typing()) }
        var every = true
        storage.enumerateAttributes(in: selection) { attributes, _, stop in
            if !flag(style, in: attributes) {
                every = false
                stop.pointee = true
            }
        }
        return every
    }

    /// `attributes` with `style` set to `on`.
    private func restyled(
        _ attributes: [NSAttributedString.Key: Any], _ style: TextStyle, _ on: Bool
    ) -> [NSAttributedString.Key: Any] {
        var out = attributes
        if style == .strike {
            out[.strikethroughStyle] = on ? NSUnderlineStyle.single.rawValue : nil
            return out
        }
        if style == .underline {
            out[.underlineStyle] = on ? NSUnderlineStyle.single.rawValue : nil
            return out
        }
        guard let font = attributes[.font] as? NSFont else { return out }
        let traits = BodyStyle.traits(of: font)
        let kind = (attributes[BodyKey.kind] as? String).map(BodyKind.init(name:)) ?? .paragraph
        let looks = Self.looks(of: attributes)
        // Code is the mail's monospace, so it takes no face of its own.
        let code = style == .code ? on : (traits.monospaced && kind != .code && looks.face == nil)
        out[.font] = BodyStyle.font(
            kind: kind, bold: style == .bold ? on : traits.bold,
            italic: style == .italic ? on : traits.italic,
            code: code, face: code ? nil : looks.face, points: looks.points)
        if code { out[BodyKey.face] = nil }
        return out
    }

    public func toggle(_ style: TextStyle) {
        let on = !isActive(style)
        guard selection.length > 0 else {
            if let view {
                view.typingAttributes = restyled(view.typingAttributes, style, on)
                onSelection()
            }
            return
        }
        let kept = selection
        let changed = NSMutableAttributedString(attributedString: storage.attributedSubstring(from: kept))
        changed.enumerateAttributes(in: NSRange(location: 0, length: changed.length)) { attributes, range, _ in
            changed.setAttributes(restyled(attributes, style, on), range: range)
        }
        replace(kept, with: changed)
        select(kept)
    }

    // MARK: Looks

    /// The face, size, colors and underline of some characters.
    public struct Looks: Equatable {
        public var face: BodyFont?
        public var points: UInt8?
        public var color: String?
        public var highlight: String?
        public var underline: Bool
    }

    /// Whether two runs differ in their words alone, and read as one.
    static func sameLook(_ one: BodySpan, _ other: BodySpan) -> Bool {
        var one = one
        one.text = other.text
        return one == other
    }

    static func looks(of attributes: [NSAttributedString.Key: Any]) -> Looks {
        Looks(
            face: (attributes[BodyKey.face] as? String).flatMap(BodyFont.init(key:)),
            points: (attributes[BodyKey.size] as? Int).map { UInt8(clamping: $0) },
            color: attributes[BodyKey.color] as? String,
            highlight: attributes[BodyKey.highlight] as? String,
            underline: (attributes[.underlineStyle] as? Int ?? 0) != 0)
    }

    /// The looks where the selection starts, or the cursor would type with.
    public var looks: Looks {
        let attributes =
            selection.length > 0
            ? storage.attributes(at: selection.location, effectiveRange: nil) : typing()
        return Self.looks(of: attributes)
    }

    /// Changes the looks of the selection, or of what the cursor types
    /// next. Pictures and list markers keep theirs.
    public func setLooks(_ edit: (inout Looks) -> Void) {
        func restyle(_ attributes: [NSAttributedString.Key: Any]) -> [NSAttributedString.Key: Any] {
            var looks = Self.looks(of: attributes)
            edit(&looks)
            return BodyStyle.looks(
                attributes, face: looks.face, points: looks.points, color: looks.color,
                highlight: looks.highlight, underline: looks.underline)
        }
        guard selection.length > 0 else {
            if let view {
                view.typingAttributes = restyle(view.typingAttributes)
                onSelection()
            }
            return
        }
        let kept = selection
        let changed = NSMutableAttributedString(attributedString: storage.attributedSubstring(from: kept))
        changed.enumerateAttributes(in: NSRange(location: 0, length: changed.length)) { attributes, range, _ in
            guard attributes[BodyKey.picture] == nil, attributes[BodyKey.marker] == nil else { return }
            changed.setAttributes(restyle(attributes), range: range)
        }
        replace(kept, with: changed)
        select(kept)
    }

    /// How the lines the selection touches sit across the width.
    public var alignment: BodyAlign {
        let starts = lineStarts()
        let line = starts.lastIndex { $0 <= selection.location } ?? 0
        return align(at: starts[line]) ?? .left
    }

    /// Sets how the lines the selection touches sit across the width.
    public func align(_ align: BodyAlign) {
        change { $0.align = align == .left ? nil : align }
    }

    /// Links the selection to `url`, or takes the link off for none.
    public func setLink(_ url: URL?) {
        guard selection.length > 0 else { return }
        let kept = selection
        let changed = NSMutableAttributedString(attributedString: storage.attributedSubstring(from: kept))
        let all = NSRange(location: 0, length: changed.length)
        if let url {
            changed.addAttribute(.link, value: url, range: all)
        } else {
            changed.removeAttribute(.link, range: all)
        }
        replace(kept, with: changed)
        select(kept)
    }

    /// Links the selection to `url` showing `words`, or puts the words in
    /// at the cursor with no selection. Words other than the selected ones
    /// take their place and their style.
    public func link(_ url: URL, words: String) {
        let kept = selection
        if kept.length > 0, substring(kept) == words { return setLink(url) }
        var attributes =
            kept.length > 0 ? storage.attributes(at: kept.location, effectiveRange: nil) : typing()
        for key in [BodyKey.marker, BodyKey.picture, BodyKey.alt, .attachment] { attributes[key] = nil }
        if attributes[.font] == nil { attributes = BodyStyle.typing }
        attributes[.link] = url
        let made = NSAttributedString(string: words, attributes: attributes)
        replace(kept, with: made)
        select(NSRange(location: kept.location, length: made.length))
    }

    /// The link on the selection, if all of it has one.
    public var selectedLink: URL? {
        var found: URL?
        var consistent = selection.length > 0
        if consistent {
            storage.enumerateAttribute(.link, in: selection) { value, _, stop in
                let url = (value as? URL) ?? (value as? String).flatMap { URL(string: $0) }
                guard let url, found == nil || found == url else {
                    consistent = false
                    stop.pointee = true
                    return
                }
                found = url
            }
        }
        return consistent ? found : nil
    }

    /// Starts or ends a list on the lines the selection touches.
    public func toggle(list: ListStyle) {
        let wanted: BodyKind = list == .bullets ? .bullet : .numbered
        let lines = lines()
        let all = touchedLines().allSatisfy { lines.indices.contains($0) && lines[$0].kind == wanted }
        change { $0.kind = all ? .paragraph : wanted }
    }

    /// The word that contains `index`.
    func word(at index: Int) -> String {
        guard storage.length > 0 else { return "" }
        let at = min(max(0, index), storage.length - 1)
        let range = (storage.string as NSString).rangeOfWord(at: at)
        return (storage.string as NSString).substring(with: range)
    }

    /// The writer taught the checker a word: the system learns it, Rust
    /// keeps it, and this message's checker ignores it from now on.
    func learn(_ word: String) {
        learnInSystem(word)
        onLearn(word)
        if let view, let spelling {
            var words = spelling.words
            if !words.contains(word.lowercased()) { words.append(word.lowercased()) }
            self.spelling = SpellingForData(languages: spelling.languages, words: words)
            _ = view
        }
    }

    /// Whether the cursor is at the start of a line's words.
    var atStartOfLine: Bool {
        selection.length == 0 && place(of: selection.location).offset == 0
    }

    /// The kind of the line the selection starts in.
    public var paragraphKind: BodyKind {
        let starts = lineStarts()
        let line = starts.lastIndex { $0 <= selection.location } ?? 0
        return kind(at: starts[line]).kind
    }

    /// Makes the lines the selection touches paragraphs, headings or code.
    public func setKind(_ kind: BodyKind) {
        change { $0.kind = kind }
    }

    /// Moves the written lines the selection touches `delta` quotes deeper
    /// or shallower. A line with no words has nothing to quote.
    public func quote(by delta: Int) {
        change { line in
            guard line.spans.contains(where: { !$0.text.isEmpty }) else { return }
            line.quote = UInt8(clamping: min(max(Int(line.quote) + delta, 0), 6))
        }
    }

    /// Takes every style off the selection and makes its lines paragraphs;
    /// with nothing selected, off the whole body. A quote stays: it is
    /// somebody else's words, not the writer's styling.
    public func clearFormatting() {
        var lines = lines()
        let first = place(of: selection.location)
        let last = place(of: NSMaxRange(selection))
        let ends = (first, last)
        guard selection.length > 0 else {
            for index in lines.indices {
                lines[index].kind = .paragraph
                lines[index].align = nil
                lines[index].spans = Self.clearing(lines[index].spans, from: 0, to: Int.max)
            }
            redraw(lines, keeping: ends)
            return
        }
        for index in first.line...last.line where lines.indices.contains(index) {
            let from = index == first.line ? first.offset : 0
            let to = index == last.line ? last.offset : Int.max
            lines[index].spans = Self.clearing(lines[index].spans, from: from, to: to)
            lines[index].kind = .paragraph
            lines[index].align = nil
        }
        redraw(lines, keeping: ends)
    }

    /// `spans` with the styles and links taken off between `from` and `to`.
    static func clearing(_ spans: [BodySpan], from: Int, to: Int) -> [BodySpan] {
        let (head, rest) = split(spans, at: from)
        let (middle, tail) = to == Int.max ? (rest, []) : split(rest, at: to - from)
        let plain = middle.map { span -> BodySpan in
            var span = span
            span.bold = false
            span.italic = false
            span.strike = false
            span.code = false
            span.link = nil
            span.underline = false
            span.color = nil
            span.highlight = nil
            span.font = nil
            span.size = nil
            return span
        }
        return head + plain + tail
    }

    // MARK: Keys

    /// Return in a list ends an empty item and otherwise starts the next
    /// one; after a heading it starts a paragraph. The words selected go
    /// first. False for any other line, which the text view handles.
    func returnPressed() -> Bool {
        var lines = lines()
        let here = place(of: selection.location)
        let end = place(of: NSMaxRange(selection))
        guard lines.indices.contains(here.line), lines.indices.contains(end.line) else { return false }
        let line = lines[here.line]
        guard line.kind.isItem || line.kind.endsAtReturn else { return false }
        let ends = (here, here)
        if selection.length == 0, line.kind.isItem, line.spans.allSatisfy({ $0.text.isEmpty }) {
            lines[here.line].kind = .paragraph
            redraw(lines, keeping: ends)
            return true
        }
        let before = Self.split(line.spans, at: here.offset).0
        let after = Self.split(lines[end.line].spans, at: end.offset).1
        lines[here.line].spans = before
        lines.removeSubrange(here.line + 1..<end.line + 1)
        var next = line
        next.spans = after
        if line.kind.endsAtReturn {
            // At the start of its words, Return makes room above the line.
            if here.offset == 0, !after.isEmpty {
                lines[here.line].kind = .paragraph
            } else {
                next.kind = .paragraph
            }
        }
        lines.insert(next, at: here.line + 1)
        redraw(lines, keeping: ends, caret: Place(line: here.line + 1, offset: 0))
        return true
    }

    /// Backspace right after an item's marker takes the marker off.
    func backspacePressed() -> Bool {
        guard selection.length == 0 else { return false }
        let at = place(of: selection.location)
        guard at.offset == 0 else { return false }
        var lines = lines()
        guard lines.indices.contains(at.line), lines[at.line].kind.isItem else { return false }
        lines[at.line].kind = .paragraph
        redraw(lines, keeping: (at, at))
        return true
    }

    /// `spans` cut after `offset` characters.
    static func split(_ spans: [BodySpan], at offset: Int) -> ([BodySpan], [BodySpan]) {
        var before: [BodySpan] = []
        var after: [BodySpan] = []
        var seen = 0
        for span in spans {
            let length = (span.text as NSString).length
            if seen + length <= offset {
                before.append(span)
            } else if seen >= offset {
                after.append(span)
            } else if span.image != nil {
                after.append(span)
            } else {
                let cut = offset - seen
                var head = span
                var tail = span
                head.text = (span.text as NSString).substring(to: cut)
                tail.text = (span.text as NSString).substring(from: cut)
                before.append(head)
                after.append(tail)
            }
            seen += length
        }
        return (before, after)
    }

    /// Draws the body again from the lines Rust would read, so that text
    /// pasted from another app looks like the rest.
    func normalize() {
        let here = place(of: selection.location)
        let end = place(of: NSMaxRange(selection))
        redraw(lines(), keeping: (here, end))
    }

    /// Draws the lines again when a change left a numbered item with the
    /// wrong number.
    func fixNumbering() {
        guard !fixing else { return }
        let starts = lineStarts()
        var number = 0
        var before: (BodyKind, Int)?
        var wrong = false
        for start in starts {
            let (kind, quote) = kind(at: start)
            if kind == .numbered {
                number = before?.0 == .numbered && before?.1 == quote ? number + 1 : 1
                let length = markerLength(at: start)
                let marker = (storage.string as NSString).substring(
                    with: NSRange(location: start, length: length))
                if marker != "\(number). " { wrong = true }
            }
            before = (kind, quote)
        }
        guard wrong else { return }
        fixing = true
        defer { fixing = false }
        let here = place(of: selection.location)
        redraw(lines(), keeping: (here, here))
    }
}

extension BodyKind {
    var isHeading: Bool {
        if case .heading = self { return true }
        return false
    }

    /// Whether Return after such a line starts a paragraph.
    var endsAtReturn: Bool { isHeading || self == .tableRow }
}
