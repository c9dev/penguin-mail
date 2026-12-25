import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The next event under the mailboxes: a bar in the event's color, a dim
/// line for when ("Next · in 20 min") and a bold one for what. A click
/// shows the calendar on the event. Rust words both lines.
struct NextEventCard: View {
    @Environment(\.accent) private var accent
    let model: NextEventModel
    let card: NextEventData

    var body: some View {
        Button {
            Task { await model.open() }
        } label: {
            HStack(spacing: 8) {
                RoundedRectangle(cornerRadius: 2)
                    .fill(card.color.isEmpty ? accent : Color(hex: card.color))
                    .frame(width: 4)
                VStack(alignment: .leading, spacing: 1) {
                    Text(card.when).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    Text(card.what).font(.callout.weight(.semibold)).lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            // The bar has a width and no height of its own, so it takes the
            // height it is offered, and in the sidebar's footer that is the
            // whole sidebar: the card then covered it, blurred.
            .fixedSize(horizontal: false, vertical: true)
            .padding(8)
            .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 8)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(card.spoken)
        .accessibilityAddTraits(.isButton)
    }
}
