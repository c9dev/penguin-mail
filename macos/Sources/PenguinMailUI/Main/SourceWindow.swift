import AppKit
import PenguinMailModel
import SwiftUI

/// A message as it arrived, headers and all, with Save As beside it. Like
/// the GTK window it is read-only, in a monospaced face.
public struct SourceWindow: View {
    let model: SourceModel

    public init(model: SourceModel) { self.model = model }

    public var body: some View {
        SourceText(text: model.data.text, label: model.data.title)
        .navigationTitle(model.data.title)
        .navigationSubtitle(model.data.subject)
        .toolbar {
            ToolbarItem {
                Button(tr("Save As…")) { Task { await model.save() } }
                    .help(tr("Save as an .eml file"))
            }
        }
        .frame(minWidth: 480, minHeight: 360)
    }
}

/// The source in AppKit's text view, which lays out only what is on screen.
/// SwiftUI's `Text` lays out all of it at once, and a message with a few
/// megabytes of photos never finished.
private struct SourceText: NSViewRepresentable {
    let text: String
    /// What a screen reader calls it.
    let label: String

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        scroll.drawsBackground = false
        scroll.borderType = .noBorder
        let view = scroll.documentView as! NSTextView
        view.layoutManager?.allowsNonContiguousLayout = true
        view.isEditable = false
        view.isRichText = false
        view.drawsBackground = false
        view.font = .monospacedSystemFont(
            ofSize: NSFont.preferredFont(forTextStyle: .body).pointSize, weight: .regular)
        view.textColor = .labelColor
        // The container adds its own padding at the sides.
        let side = 14 - (view.textContainer?.lineFragmentPadding ?? 0)
        view.textContainerInset = NSSize(width: side, height: 14)
        view.setAccessibilityLabel(label)
        view.string = text
        return scroll
    }

    /// A window's message never changes.
    func updateNSView(_ scroll: NSScrollView, context: Context) {}
}
