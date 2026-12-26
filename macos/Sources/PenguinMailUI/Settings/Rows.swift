import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// A pane's groups as Rust built them: a titled `Section` each, a switch or
/// a picker for each row, the row's line under it. A row Rust turned off is
/// drawn disabled. Nothing here knows what a key means; a change hands the
/// key back to the model.
struct PaneForm: View {
    let groups: [PaneGroup]
    let setSwitch: (String, Bool) -> Void
    let choose: (String, UInt32) -> Void

    var body: some View {
        ForEach(Array(groups.enumerated()), id: \.offset) { _, group in
            Section {
                ForEach(Array(group.rows.enumerated()), id: \.offset) { _, row in
                    RowView(row: row, setSwitch: setSwitch, choose: choose)
                }
            } header: {
                if let title = group.title { Text(title) }
            } footer: {
                if let description = group.description { Text(description) }
            }
        }
    }
}

struct RowView: View {
    let row: PaneRow
    let setSwitch: (String, Bool) -> Void
    let choose: (String, UInt32) -> Void

    var body: some View {
        switch row {
        case .switch(let key, let title, let line, let on, let enabled):
            LabeledRow(title: title, line: line) {
                Toggle(
                    title,
                    isOn: Binding(get: { on }, set: { setSwitch(key, $0) })
                )
                .labelsHidden()
                .toggleStyle(.switch)
            }
            .disabled(!enabled)
        case .choice(let key, let title, let line, let labels, let selected, let enabled):
            LabeledRow(title: title, line: line) {
                Picker(
                    title,
                    selection: Binding(
                        get: { Int(selected) },
                        set: { choose(key, UInt32($0)) })
                ) {
                    ForEach(Array(labels.enumerated()), id: \.offset) { index, label in
                        Text(label).tag(index)
                    }
                }
                .labelsHidden()
                .fixedSize()
            }
            .disabled(!enabled)
        }
    }
}

/// A row's title and its line in secondary text, with the control at the
/// trailing edge. The line is also the row's help, for the pointer and a
/// screen reader. With no control of its own it is the label of a switch or a
/// group, and its words are that control's name.
struct LabeledRow<Control: View>: View {
    let title: String
    let line: String?
    @ViewBuilder let control: Control

    var body: some View {
        // Holding its parts apart would keep the words from the control
        // around it, which then has no name.
        if Control.self == EmptyView.self {
            row
        } else {
            row.accessibilityElement(children: .contain)
        }
    }

    private var row: some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                if let line {
                    Text(line).font(.callout).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 12)
            control
        }
        .help(line ?? "")
    }
}
