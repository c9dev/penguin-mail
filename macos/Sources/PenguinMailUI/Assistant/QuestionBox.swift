import AppKit
import PenguinMailModel
import SwiftUI

/// The box a question is typed in: a text view that grows to four lines,
/// sends on Return, starts a line on Shift-Return, and leaves Return to the
/// input method while text is being composed (a Japanese or Chinese
/// candidate is picked with it).
struct QuestionBox: NSViewRepresentable {
    @Binding var text: String
    @Binding var height: CGFloat
    /// What a screen reader calls the field.
    let label: String
    let send: () -> Void

    static let maxLines: CGFloat = 4

    /// The box's height for text that is `content` points tall, between
    /// one line and four.
    static func height(content: CGFloat, line: CGFloat, inset: CGFloat) -> CGFloat {
        min(max(content, line) , line * maxLines) + inset * 2
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = false
        scroll.borderType = .noBorder
        let view = scroll.documentView as! NSTextView
        view.delegate = context.coordinator
        view.isRichText = false
        view.importsGraphics = false
        view.allowsUndo = true
        view.drawsBackground = false
        view.font = .preferredFont(forTextStyle: .body)
        view.textContainerInset = NSSize(width: 4, height: 4)
        view.isAutomaticQuoteSubstitutionEnabled = false
        view.setAccessibilityLabel(label)
        view.string = text
        context.coordinator.measure(view, in: scroll)
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let view = scroll.documentView as? NSTextView else { return }
        view.setAccessibilityLabel(label)
        if view.string != text {
            view.string = text
            context.coordinator.measure(view, in: scroll)
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    @MainActor final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: QuestionBox

        init(_ parent: QuestionBox) { self.parent = parent }

        func textDidChange(_ notification: Notification) {
            guard let view = notification.object as? NSTextView,
                let scroll = view.enclosingScrollView
            else { return }
            parent.text = view.string
            measure(view, in: scroll)
        }

        func textView(_ view: NSTextView, doCommandBy selector: Selector) -> Bool {
            let lineBreak = selector == #selector(NSResponder.insertLineBreak(_:))
            guard selector == #selector(NSResponder.insertNewline(_:)) || lineBreak else {
                return false
            }
            let shift = NSApp.currentEvent?.modifierFlags.contains(.shift) == true || lineBreak
            switch AssistantModel.returnKey(shift: shift, composing: view.hasMarkedText()) {
            case .send:
                parent.send()
            case .newline:
                view.insertNewlineIgnoringFieldEditor(nil)
            case .passThrough:
                return false
            }
            return true
        }

        func measure(_ view: NSTextView, in scroll: NSScrollView) {
            guard let layout = view.layoutManager, let container = view.textContainer else { return }
            layout.ensureLayout(for: container)
            let content = layout.usedRect(for: container).height
            let line = layout.defaultLineHeight(for: view.font ?? .preferredFont(forTextStyle: .body))
            let inset = view.textContainerInset.height
            let height = QuestionBox.height(content: content, line: line, inset: inset)
            scroll.hasVerticalScroller = content > line * QuestionBox.maxLines
            if abs(parent.height - height) > 0.5 {
                DispatchQueue.main.async { self.parent.height = height }
            }
        }
    }
}
