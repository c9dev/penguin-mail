import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The card above a message that offers to translate it. Rust words every
/// state of it; this draws the words and sends the presses back.
struct TranslationCard: View {
    let card: TranslationCardData
    let translate: () -> Void
    let never: (String) -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: "translate")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(card.title).font(.headline)
                if !card.line.isEmpty {
                    Text(card.line)
                        .font(.caption)
                        .foregroundStyle(card.problem ? Color.red : Color.secondary)
                }
            }
            Spacer()
            if let choice = card.never {
                Button(choice.title) { never(choice.language) }
                    .buttonStyle(.borderless)
            }
            Button(card.button, action: translate)
                .disabled(!card.enabled)
        }
        .padding(10)
        .background(.bar)
    }
}

/// What Never Translate said, with its Undo.
struct NeverTranslatedNote: View {
    let note: NeverTranslated
    let undo: () -> Void
    let dismiss: () -> Void

    var body: some View {
        HStack {
            Text(note.line)
            Spacer()
            Button(tr("Undo"), action: undo)
            Button(action: dismiss) { Image(systemName: "xmark") }
                .buttonStyle(.borderless)
                .accessibilityLabel(tr("Cancel"))
        }
        .padding(8)
        .background(.bar)
        .task(id: note.language) {
            try? await Task.sleep(for: .seconds(6))
            dismiss()
        }
    }
}

/// What the engine said about the message: whether its signature held, or
/// whose key opened it. Rust words it; the tone sets the colour.
struct SealCard: View {
    let seal: SealData

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: symbol)
                .foregroundStyle(color)
            VStack(alignment: .leading, spacing: 2) {
                Text(seal.title).font(.headline)
                if let detail = seal.detail {
                    Text(detail).font(.caption).foregroundStyle(.secondary)
                }
            }
            Spacer()
        }
        .padding(10)
        .background(.bar)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Self.spoken(seal))
    }

    /// What a screen reader says: the tone first, since the colour and the
    /// symbol are what tell a good signature from a failed one, then
    /// Rust's two lines.
    static func spoken(_ seal: SealData) -> String {
        [seal.toneName, seal.title, seal.detail].compactMap { $0 }.joined(separator: ". ")
    }

    private var symbol: String {
        switch seal.tone {
        case .good: "checkmark.seal.fill"
        case .bad: "exclamationmark.triangle.fill"
        case .unchecked: "questionmark.circle"
        }
    }

    private var color: Color {
        switch seal.tone {
        case .good: .green
        case .bad: .red
        case .unchecked: .secondary
        }
    }
}
