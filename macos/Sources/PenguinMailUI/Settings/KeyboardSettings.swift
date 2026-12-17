import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Keyboard: the keys of each action as keycaps, and the sheet that records
/// a new one. Rust lists the rows and decides what a recorded key does.
struct KeyboardSettings: View {
    @Bindable var model: SettingsModel

    var body: some View {
        Form {
            if let pane = model.keyboard {
                Section {
                    LabeledRow(title: pane.presetTitle, line: pane.presetLine) {
                        Picker(
                            pane.presetTitle,
                            selection: Binding(
                                get: { Int(pane.presetSelected) },
                                set: { index in
                                    Task { await model.choose("shortcut-preset", UInt32(index), in: .keyboard) }
                                })
                        ) {
                            ForEach(Array(pane.presetLabels.enumerated()), id: \.offset) { index, label in
                                Text(label).tag(index)
                            }
                        }
                        .labelsHidden()
                        .fixedSize()
                    }
                }
                ForEach(Array(numbered(pane).enumerated()), id: \.offset) { _, section in
                    Section(section.title) {
                        ForEach(section.rows, id: \.number) { entry in
                            KeyRow(model: model, pane: pane, row: entry.row, number: entry.number)
                        }
                    }
                }
                Section {
                    Button(pane.resetTitle) { Task { await model.resetKeys() } }
                        .disabled(!pane.canReset)
                } footer: {
                    Text(pane.footer)
                }
            }
        }
        .formStyle(.grouped)
        .task { await model.load(.keyboard) }
        .sheet(item: $model.recording) { sheet in
            RecordingSheet(model: model, sheet: sheet)
        }
    }

    /// The rows with the number Rust knows each by: one list in the pane's
    /// order across the sections.
    private func numbered(_ pane: PenguinMailFFI.KeyboardPane) -> [(title: String, rows: [(number: UInt32, row: KeyRowData)])] {
        var next: UInt32 = 0
        return pane.sections.map { section in
            (
                section.title,
                section.rows.map { row in
                    defer { next += 1 }
                    return (next, row)
                }
            )
        }
    }
}

private struct KeyRow: View {
    let model: SettingsModel
    let pane: PenguinMailFFI.KeyboardPane
    let row: KeyRowData
    let number: UInt32

    var body: some View {
        HStack {
            Button {
                model.beginRecording(row: number, title: row.title, heading: row.recordHeading)
            } label: {
                HStack {
                    Text(row.title)
                    Spacer()
                    ForEach(Array(row.labels.enumerated()), id: \.offset) { _, label in
                        Keycap(label)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(row.help)
            .accessibilityHint(row.help)
            if row.changed {
                Button {
                    Task { await model.restoreKey(row: number) }
                } label: {
                    Image(systemName: "arrow.uturn.backward")
                }
                .buttonStyle(.borderless)
                .help(pane.restoreTip)
                .accessibilityLabel(row.restoreName)
            }
        }
    }
}

private struct Keycap: View {
    let label: String
    init(_ label: String) { self.label = label }

    var body: some View {
        Text(label)
            .font(.system(.body, design: .rounded).weight(.medium))
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(.quaternary, in: RoundedRectangle(cornerRadius: 5))
    }
}

/// The sheet that waits for a key. Escape and Backspace are Rust's to
/// read like any other press.
private struct RecordingSheet: View {
    let model: SettingsModel
    @Bindable var sheet: KeyRecording

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(sheet.heading).font(.headline)
            Text(sheet.body).fixedSize(horizontal: false, vertical: true)
            HStack {
                Button(tr("Cancel")) { model.recording = nil }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                if sheet.asking && sheet.canSwap {
                    Button(tr("Swap")) { Task { await model.swapKeys() } }
                        .buttonStyle(.borderedProminent)
                        .keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(20)
        .frame(width: 400)
        .background(KeyRecorder(listening: !sheet.asking) { press in Task { await model.press(press) } })
    }
}
