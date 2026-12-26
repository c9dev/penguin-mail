import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What the assistant did under one question: a folded "What it did" with
/// a row per step, then what the person must see whatever is folded, the
/// questions waiting on them and the reply.
struct TurnView: View {
    let turn: TurnData
    let model: AssistantModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if hasSteps {
                DisclosureGroup(
                    isExpanded: Binding(
                        get: { model.isOpen(turn) }, set: { model.setOpen(turn, $0) })
                ) {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(Array(turn.rows.enumerated()), id: \.offset) { _, row in
                            StepRow(row: row)
                        }
                    }
                    .padding(.top, 4)
                } label: {
                    HStack(spacing: 6) {
                        Text(tr("What it did")).bold()
                        Text(turn.summary).foregroundStyle(.secondary).lineLimit(1)
                        if turn.mark == .failed {
                            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.red)
                                .accessibilityHidden(true)
                        }
                    }
                }
            }
            ForEach(Array(turn.rows.enumerated()), id: \.offset) { _, row in
                switch row {
                case .reply(_, let blocks): MarkdownText(blocks: blocks)
                case .card(let card): ApprovalCard(card: card, model: model)
                default: EmptyView()
                }
            }
            if let status = turn.status {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text(status).foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var hasSteps: Bool {
        turn.rows.contains {
            switch $0 {
            case .thinking, .tool: true
            default: false
            }
        }
    }

    /// One thinking or tool step under "What it did". A tool step opens to
    /// its input, its result and the identifier of the call.
    private struct StepRow: View {
        let row: RowData

        var body: some View {
            switch row {
            case .thinking(let title, let text, let working):
                DisclosureGroup {
                    Text(text).font(.callout).foregroundStyle(.secondary)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } label: {
                    HStack(spacing: 6) {
                        if working { ProgressView().controlSize(.small) }
                        Text(title)
                    }
                }
            case .tool(let id, _, let title, let summary, let state, let word, let input, let output, let identity):
                DisclosureGroup {
                    VStack(alignment: .leading, spacing: 4) {
                        detail(input)
                        detail(output)
                        if !identity.isEmpty || !id.isEmpty {
                            Text(identity.isEmpty ? id : identity)
                                .font(.caption).foregroundStyle(.tertiary)
                        }
                    }
                } label: {
                    HStack(spacing: 6) {
                        icon(state)
                        Text(title)
                        Text(summary).foregroundStyle(.secondary).lineLimit(1)
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityLabel(Self.spoken(title: title, summary: summary, stateWord: word))
                }
            default:
                EmptyView()
            }
        }

        /// What a screen reader says for a tool row: the state is part of
        /// it, since the icon that shows it is not read.
        static func spoken(title: String, summary: String, stateWord: String) -> String {
            [title, summary, stateWord].filter { !$0.isEmpty }.joined(separator: ", ")
        }

        @ViewBuilder private func icon(_ state: ToolStateData) -> some View {
            switch state {
            case .running: ProgressView().controlSize(.small)
            case .done:
                // SwiftUI takes a tick for "selected".
                Image(systemName: "checkmark.circle").foregroundStyle(.secondary)
                    .accessibilityRemoveTraits(.isSelected)
            case .failed: Image(systemName: "xmark.octagon.fill").foregroundStyle(.red)
            }
        }

        @ViewBuilder private func detail(_ text: String) -> some View {
            if !text.isEmpty {
                Text(text)
                    .font(.system(.caption, design: .monospaced))
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    /// The same words the tool rows speak, for tests.
    static func spoken(title: String, summary: String, stateWord: String) -> String {
        StepRow.spoken(title: title, summary: summary, stateWord: stateWord)
    }
}
