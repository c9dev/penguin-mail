import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// A question the assistant asks before it acts: Allow, Don't Allow, and
/// Always Allow where Rust offers it. Once answered the buttons give way
/// to Rust's word for the answer. The card reads as one element with its
/// question, so a screen reader hears what is asked before the buttons.
struct ApprovalCard: View {
    let card: CardData
    let model: AssistantModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(card.question)
                .fixedSize(horizontal: false, vertical: true)
            if !card.lines.isEmpty { UnsubscribeLines(card: card, model: model) }
            if let answer = card.answer {
                Text(answer).font(.callout).foregroundStyle(.secondary)
            } else {
                HStack {
                    Button(tr("Don't Allow")) { model.decide(card: card.id, .dontAllow) }
                    // No button is the default: Return in the question box or a
                    // stray Return must never approve what the model asked for.
                    Button(tr("Allow")) { model.decide(card: card.id, .allow) }
                    if card.always {
                        Button(tr("Always Allow")) { model.decide(card: card.id, .alwaysAllow) }
                    }
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: 8))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Self.spoken(card))
    }

    /// What a screen reader says for the card as a whole.
    static func spoken(_ card: CardData) -> String {
        [card.question, card.answer].compactMap { $0 }.joined(separator: " ")
    }
}
