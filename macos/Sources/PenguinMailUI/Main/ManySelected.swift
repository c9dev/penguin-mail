import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The reading pane while several conversations are selected: how many,
/// in Rust's words, and the actions that reach all of them.
struct ManySelected: View {
    let model: MainModel

    var body: some View {
        VStack(spacing: 16) {
            Image(systemName: "rectangle.stack")
                .font(.system(size: 44))
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            Text(model.selectionFacts?.title ?? "")
                .font(.title2)
            if let facts = model.selectionFacts {
                HStack {
                    Button(facts.readTitle) {
                        Task { await model.perform(facts.anyUnread ? .markRead : .markUnread) }
                    }
                    Button(facts.flagTitle) { Task { await model.perform(.toggleFlag) } }
                    Button(MainAction.archive.title(flagged: false, unread: false)) {
                        Task { await model.perform(.archive) }
                    }
                    Button(MainAction.trash.title(flagged: false, unread: false), role: .destructive) {
                        Task { await model.perform(.trash) }
                    }
                }
                .controlSize(.large)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
    }
}
