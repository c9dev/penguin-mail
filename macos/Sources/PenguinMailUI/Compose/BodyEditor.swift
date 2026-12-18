import AppKit
import PenguinMailModel
import SwiftUI

/// The text view that edits the body. A paste from another app brings its
/// own fonts and colors, so it goes through the lines Rust reads and comes
/// out drawn as the rest of the body is.
final class BodyTextView: NSTextView {
    weak var body: BodyText?

    override func paste(_ sender: Any?) {
        super.paste(sender)
        body?.selection = selectedRange()
        body?.normalize()
    }
}

/// The body of the message, in a text view over the model's storage. The
/// text view gives the writer what every Mac text field has: Undo and Redo
/// of typing and formatting, the spelling and substitutions the person has
/// chosen, drag and drop and the services menu.
struct BodyEditor: NSViewRepresentable {
    let body: BodyText

    func makeCoordinator() -> Coordinator {
        Coordinator(body: body)
    }

    func makeNSView(context: Context) -> NSScrollView {
        let textView = Self.makeTextView(body: body)
        textView.delegate = context.coordinator
        let scroll = NSScrollView()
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

    func updateNSView(_ scroll: NSScrollView, context: Context) {}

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
