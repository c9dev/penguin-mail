import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The card above a queued message: when it goes, or why it has not gone
/// and when the next try is, with the buttons Rust offers for it.
struct QueuedCard: View {
    let card: QueuedCardData
    let press: (QueuedButtonKind) -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: "paperplane")
                .font(.title2)
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 4) {
                Text(card.title).font(.headline)
                Text(card.detail).font(.caption).foregroundStyle(.secondary)
                HStack {
                    ForEach(card.buttons, id: \.kind) { button in
                        Button(button.title) { press(button.kind) }
                            .buttonStyle(.bordered)
                            .tint(button.kind == .delete ? .red : nil)
                    }
                }
                .padding(.top, 4)
            }
            Spacer(minLength: 0)
        }
        .padding(12)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
        .padding(.horizontal, 12)
        .padding(.top, 8)
    }
}

extension MainModel {
    /// A queued card's button.
    func pressQueued(_ kind: QueuedButtonKind) {
        Task {
            switch kind {
            case .edit: await editQueued()
            case .sendNow: await sendQueued()
            case .delete: await dropQueued()
            case .cancelSend: await cancelScheduled()
            }
        }
    }
}
