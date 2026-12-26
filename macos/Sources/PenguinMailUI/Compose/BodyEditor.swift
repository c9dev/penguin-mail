import AppKit
import PenguinMailModel
import SwiftUI

/// The text view that edits the body. A paste from another app brings its
/// own fonts and colors, so it goes through the lines Rust reads and comes
/// out drawn as the rest of the body is.
final class BodyTextView: NSTextView {
    weak var body: BodyText?
    /// Where files to paste are read from. A test leaves the person's own
    /// clipboard alone.
    var clipboard = NSPasteboard.general

    /// What the pasteboard offers, as the MIME types Rust asks about.
    static func mimeTypes(of board: NSPasteboard) -> [String] {
        var types: [String] = []
        for type in board.types ?? [] {
            let name: String
            switch type {
            case .string: name = "text/plain"
            case .html: name = "text/html"
            case .rtf, .rtfd: name = "text/rtf"
            case .fileURL, .URL: name = "text/uri-list"
            case .tiff, .png: name = "image/png"
            default: name = type.rawValue
            }
            if !types.contains(name) { types.append(name) }
        }
        return types
    }

    override func becomeFirstResponder() -> Bool {
        let taken = super.becomeFirstResponder()
        if taken { body?.applySpelling() }
        return taken
    }

    /// The files on `board`, which a text view of its own would write into
    /// the message as paths.
    static func files(on board: NSPasteboard) -> [URL] {
        let found = board.readObjects(
            forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true])
        return found as? [URL] ?? []
    }

    override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        guard !Self.files(on: sender.draggingPasteboard).isEmpty else {
            return super.draggingEntered(sender)
        }
        return isEditable ? .copy : []
    }

    override func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation {
        guard !Self.files(on: sender.draggingPasteboard).isEmpty else {
            return super.draggingUpdated(sender)
        }
        return isEditable ? .copy : []
    }

    override func prepareForDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        guard !Self.files(on: sender.draggingPasteboard).isEmpty else {
            return super.prepareForDragOperation(sender)
        }
        return isEditable
    }

    /// Files dropped on the words go into the message: a picture where it was
    /// dropped, any other file as an attachment.
    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        let files = Self.files(on: sender.draggingPasteboard)
        guard !files.isEmpty else { return super.performDragOperation(sender) }
        guard isEditable, let body else { return false }
        body.select(
            NSRange(
                location: characterIndexForInsertion(at: convert(sender.draggingLocation, from: nil)),
                length: 0))
        return body.onFiles(files)
    }

    override func concludeDragOperation(_ sender: (any NSDraggingInfo)?) {
        if let sender, !Self.files(on: sender.draggingPasteboard).isEmpty { return }
        super.concludeDragOperation(sender)
    }

    override func paste(_ sender: Any?) {
        let files = Self.files(on: clipboard)
        if !files.isEmpty, body?.onFiles(files) == true { return }
        // Source is plain words, whatever the other app copied.
        if body?.isMarkdown == true { return pasteAsPlainText(sender) }
        let board = NSPasteboard.general
        // A picture and no words is a picture for the body.
        if let body, board.string(forType: .string) == nil, let image = NSImage(pasteboard: board),
            let png = image.pngData, body.onPasteImage(png)
        {
            return
        }
        if let body, let text = board.string(forType: .string),
            body.onPaste(text, Self.mimeTypes(of: board))
        {
            return
        }
        super.paste(sender)
        body?.selection = selectedRange()
        body?.normalize()
    }
}

/// The scroll view that hands the cursor to the text when its window
/// shows it, once, at the start of the body. The window's own first
/// responder is chosen after the view is in place, so the hand-over waits
/// a turn of the run loop.
final class BodyScrollView: NSScrollView {
    var takesFocus = false

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard takesFocus, window != nil, let text = documentView as? NSTextView else { return }
        takesFocus = false
        DispatchQueue.main.async { [weak text] in
            guard let text, let window = text.window else { return }
            window.makeFirstResponder(text)
            text.setSelectedRange(NSRange(location: 0, length: 0))
        }
    }
}

/// The body of the message, in a text view over the model's storage. The
/// text view gives the writer what every Mac text field has: Undo and Redo
/// of typing and formatting, the spelling and substitutions the person has
/// chosen, drag and drop and the services menu.
struct BodyEditor: NSViewRepresentable {
    let body: BodyText
    /// Whether the text takes the cursor when its window opens: a reply
    /// already knows who it goes to, so the writer starts on the words.
    var takesFocus = false
    /// Whether the text takes keys, pastes and drops. The words stay
    /// selectable when it does not.
    var editable = true

    func makeCoordinator() -> Coordinator {
        Coordinator(body: body)
    }

    func makeNSView(context: Context) -> NSScrollView {
        let textView = Self.makeTextView(body: body)
        textView.delegate = context.coordinator
        textView.isEditable = editable
        let scroll = BodyScrollView()
        scroll.takesFocus = takesFocus
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = false
        scroll.documentView = textView
        return scroll
    }

    /// A text view over the body's storage, set up the way the composer
    /// shows it.
    @MainActor
    static func makeTextView(body: BodyText) -> BodyTextView {
        let textView = BodyTextView(usingTextLayoutManager: true)
        textView.body = body
        if let content = textView.textContentStorage {
            content.textStorage = body.storage
        } else {
            textView.layoutManager?.replaceTextStorage(body.storage)
        }
        textView.isRichText = true
        textView.importsGraphics = false
        textView.allowsUndo = true
        textView.drawsBackground = false
        textView.isContinuousSpellCheckingEnabled = true
        textView.textContainerInset = NSSize(width: 6, height: 8)
        textView.typingAttributes = BodyStyle.typing
        textView.setAccessibilityLabel(tr("Message"))
        textView.minSize = .zero
        textView.maxSize = NSSize(
            width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.autoresizingMask = [.width]
        textView.textContainer?.widthTracksTextView = true
        body.view = textView
        return textView
    }

    /// The address a click on `link` may open: http, https and mailto only.
    static func openable(_ link: Any) -> URL? {
        let url = (link as? URL) ?? (link as? String).flatMap { URL(string: $0) }
        guard let url, let scheme = url.scheme?.lowercased(),
            ["http", "https", "mailto"].contains(scheme)
        else { return nil }
        return url
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let text = scroll.documentView as? NSTextView, text.isEditable != editable else { return }
        text.isEditable = editable
    }

    static func dismantleNSView(_ scroll: NSScrollView, coordinator: Coordinator) {
        coordinator.body.view = nil
    }

    @MainActor
    final class Coordinator: NSObject, NSTextViewDelegate {
        let body: BodyText

        init(body: BodyText) {
            self.body = body
        }

        func textViewDidChangeSelection(_ notification: Notification) {
            guard let view = notification.object as? NSTextView else { return }
            body.selection = view.selectedRange()
            body.onSelection()
        }

        func textDidChange(_ notification: Notification) {
            body.fixNumbering()
        }

        /// The marker of an item is not what the writer types next.
        func textView(
            _ view: NSTextView, shouldChangeTypingAttributes old: [String: Any],
            toAttributes new: [NSAttributedString.Key: Any]
        ) -> [NSAttributedString.Key: Any] {
            var kept = new
            kept[BodyKey.marker] = nil
            kept[BodyKey.picture] = nil
            return kept
        }

        /// Learn Spelling in the context menu also tells Rust, so the word
        /// is kept for every message and listed in Settings.
        func textView(
            _ view: NSTextView, menu: NSMenu, for event: NSEvent, at charIndex: Int
        ) -> NSMenu? {
            for item in menu.items where item.action == Selector(("learnSpelling:")) {
                item.representedObject = body.word(at: charIndex)
                item.target = self
                item.action = #selector(learn(_:))
            }
            // A picture's menu offers its words first, as GTK's does.
            if let picture = body.picture(near: charIndex) {
                let describe = NSMenuItem(
                    title: tr("Describe Picture…"), action: #selector(describe(_:)), keyEquivalent: "")
                describe.target = self
                describe.representedObject = picture.range.location
                menu.insertItem(.separator(), at: 0)
                menu.insertItem(describe, at: 0)
            }
            return menu
        }

        @objc func describe(_ item: NSMenuItem) {
            guard let location = item.representedObject as? Int else { return }
            body.onDescribe(location)
        }

        @objc func learn(_ item: NSMenuItem) {
            guard let word = item.representedObject as? String, !word.isEmpty else { return }
            body.learn(word)
        }

        /// A link in the body is the writer's or a quoted message's, and may
        /// name anything: a click opens only web and mail addresses, and
        /// does nothing for the rest.
        func textView(_ view: NSTextView, clickedOnLink link: Any, at index: Int) -> Bool {
            if let url = BodyEditor.openable(link) { NSWorkspace.shared.open(url) }
            return true
        }

        func textView(_ view: NSTextView, doCommandBy selector: Selector) -> Bool {
            switch selector {
            case #selector(NSResponder.insertNewline(_:)):
                return body.returnPressed()
            case #selector(NSResponder.deleteBackward(_:)):
                return body.backspacePressed()
            default:
                return false
            }
        }
    }
}
