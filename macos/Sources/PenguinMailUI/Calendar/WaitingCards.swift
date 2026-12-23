import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// "Waiting for your answer": a card for each invitation not yet answered,
/// with Rust's when and detail. The card opens the event; Open mail, where
/// Rust gives the thread, shows the conversation it came in.
struct WaitingCards: View {
    let side: CalendarSidebarModel
    let cards: [WaitingCardData]

    var body: some View {
        if !cards.isEmpty {
            Section(tr("Waiting for your answer")) {
                ForEach(cards, id: \.listID) { card in
                    WaitingCardView(card: card, open: { side.open(card) }, mail: { side.openMail(of: card) })
                }
            }
        }
    }
}

extension WaitingCardData {
    /// One card for each occurrence, apart from every row of the list.
    var listID: String { "waiting/\(spot.account)/\(spot.calendar)/\(spot.id)/\(spot.start)" }
}

struct WaitingCardView: View {
    @Environment(\.accentText) private var accentText
    let card: WaitingCardData
    let open: () -> Void
    let mail: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "envelope.badge").foregroundStyle(accentText)
            VStack(alignment: .leading, spacing: 1) {
                Button(action: open) {
                    Text(card.title).lineLimit(1)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(card.title)
                .accessibilityHint(card.detail)
                HStack(spacing: 4) {
                    Text(card.when).font(.caption).foregroundStyle(.secondary)
                    if card.mail != nil {
                        Text("·").font(.caption).foregroundStyle(.secondary)
                        Button(tr("Open mail"), action: mail)
                            .buttonStyle(.link).font(.caption)
                            .accessibilityLabel(card.mailName)
                    }
                }
            }
            Spacer(minLength: 0)
        }
    }
}
