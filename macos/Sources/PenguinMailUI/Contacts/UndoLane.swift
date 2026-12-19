import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What Contacts says under the list after a change: Rust's words, and Undo
/// while Rust offers it. The lane goes when its seconds are up.
struct UndoLane: View {
    let model: ContactsModel

    var body: some View {
        if let lane = model.lane {
            HStack(spacing: 8) {
                Text(lane.words)
                    .font(.callout).lineLimit(3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if lane.undo {
                    Button(tr("Undo")) { Task { await model.undo() } }
                        .buttonStyle(.link)
                        .accessibilityHint(lane.words)
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .background(.bar)
            .accessibilityElement(children: .contain)
            .transition(.move(edge: .bottom).combined(with: .opacity))
        }
    }
}
