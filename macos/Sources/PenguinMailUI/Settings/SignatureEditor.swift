import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// A signature box with Bold, Italic and Link over it. The box holds
/// Markdown or HTML as text, and Rust's `markSignature` writes the marks
/// around the selection, so they match the GTK app's. Command-B, Command-I
/// and Command-K do the same while the box has the focus.
struct SignatureEditor: View {
    @Binding var text: String
    let label: String
    var minHeight: CGFloat = 70
    @State private var selection: TextSelection?
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 2) {
                markButton(.bold, title: tr("Bold"), symbol: "bold", key: "b")
                markButton(.italic, title: tr("Italic"), symbol: "italic", key: "i")
                markButton(.link, title: tr("Link"), symbol: "link", key: "k")
            }
            TextEditor(text: $text, selection: $selection)
                .focused($focused)
                .frame(minHeight: minHeight)
                .border(.separator)
                .accessibilityLabel(label)
        }
    }

    private func markButton(_ mark: SignatureMark, title: String, symbol: String, key: KeyEquivalent)
        -> some View
    {
        Button {
            let marked = SignatureMarking.apply(mark, to: text, selection: selection)
            text = marked.text
            selection = marked.selection
            focused = true
        } label: {
            Label(title, systemImage: symbol).labelStyle(.iconOnly)
        }
        .buttonStyle(.borderless)
        // Only the box with the focus takes the keys, as GTK's does.
        .keyboardShortcut(focused ? KeyboardShortcut(key) : nil)
        .help(title)
        .accessibilityLabel(title)
    }
}

/// Turns SwiftUI's selection into the scalar offsets `markSignature` counts
/// in, and its answer back into a selection.
enum SignatureMarking {
    static func apply(_ mark: SignatureMark, to text: String, selection: TextSelection?)
        -> (text: String, selection: TextSelection)
    {
        let range = selectedRange(selection, in: text)
        let scalars = text.unicodeScalars
        let start = scalars.distance(from: scalars.startIndex, to: range.lowerBound)
        let end = scalars.distance(from: scalars.startIndex, to: range.upperBound)
        let marked = markSignature(text: text, start: UInt32(start), end: UInt32(end), mark: mark)
        let new = marked.text.unicodeScalars
        let from = new.index(new.startIndex, offsetBy: Int(marked.start), limitedBy: new.endIndex)
            ?? new.endIndex
        let to = new.index(new.startIndex, offsetBy: Int(marked.end), limitedBy: new.endIndex)
            ?? new.endIndex
        return (marked.text, TextSelection(range: from..<to))
    }

    /// The selected range, the cursor as an empty one, or the end of the
    /// text when nothing was ever selected.
    static func selectedRange(_ selection: TextSelection?, in text: String) -> Range<String.Index> {
        let end = text.endIndex
        guard let selection else { return end..<end }
        let range: Range<String.Index>? =
            switch selection.indices {
            case .selection(let range): range
            case .multiSelection(let ranges): ranges.ranges.first
            @unknown default: nil
            }
        guard let range, range.upperBound <= end else { return end..<end }
        return range
    }
}
