import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The chat: the person's questions and what the assistant answered, which
/// follows the end while the reader is at the end and jumps to it when a
/// question is asked.
struct TranscriptView: View {
    let model: AssistantModel
    @State private var atEnd = true
    private let end = "end"

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 14) {
                    ForEach(model.entries) { entry in
                        EntryView(entry: entry, model: model).id(entry.id)
                    }
                    Color.clear.frame(height: 1).id(end)
                }
                .padding(12)
            }
            .onScrollGeometryChange(for: Bool.self) { geometry in
                geometry.contentOffset.y + geometry.containerSize.height
                    >= geometry.contentSize.height - 24
            } action: { _, now in
                atEnd = now
            }
            .onChange(of: model.questions) {
                proxy.scrollTo(end, anchor: .bottom)
            }
            .onChange(of: model.entries) {
                if atEnd { proxy.scrollTo(end, anchor: .bottom) }
            }
        }
    }

    private struct EntryView: View {
        let entry: AssistantModel.Entry
        let model: AssistantModel

        var body: some View {
            switch entry.kind {
            case .you(let text):
                VStack(alignment: .leading, spacing: 2) {
                    Text(tr("You")).font(.headline)
                    Text(text).textSelection(.enabled)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .combine)
            case .turn(let turn):
                TurnView(turn: turn, model: model)
            case .note(let text, let problem):
                Text(text)
                    .foregroundStyle(problem ? Color.red : Color.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
            case .card(let card):
                ApprovalCard(card: card, model: model)
            }
        }
    }
}
