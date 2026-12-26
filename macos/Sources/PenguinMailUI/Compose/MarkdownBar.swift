import PenguinMailModel
import SwiftUI

/// The bar under the header that notices Markdown typed into a styled body
/// and offers to turn it into formatting.
struct MarkdownBar: View {
    let model: ComposeModel

    var body: some View {
        HStack(spacing: 8) {
            Text(tr("This looks like Markdown"))
                .lineLimit(1)
            Spacer(minLength: 8)
            Button(tr("Format")) { Task { await model.formatTyped() } }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
                .help(tr("Turn the Markdown into rich text"))
            Button {
                model.dismissMarkdownBar()
            } label: {
                Label(tr("Dismiss"), systemImage: "xmark")
                    .labelStyle(.iconOnly)
            }
            .buttonStyle(.borderless)
            .help(tr("Dismiss"))
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 6)
        .background(.quaternary)
        .accessibilityElement(children: .contain)
    }
}
