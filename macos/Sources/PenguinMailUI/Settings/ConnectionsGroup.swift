import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Where the assistant gets its answers: a row for each connection that
/// opens to its address, key and provider and a Test button, then what was
/// found on this computer. A saved key is never shown: its field is empty,
/// and Rust says whether one is saved.
struct ConnectionsGroup: View {
    let model: AIConnectionsModel

    var body: some View {
        if let connections = model.connections {
            Section {
                ForEach(connections.rows, id: \.key) { row in
                    ConnectionRow(model: model, row: row)
                }
            } header: {
                Text(connections.title)
            } footer: {
                Text(connections.description)
            }
        }
        FoundGroup(model: model)
    }
}

private struct ConnectionRow: View {
    let model: AIConnectionsModel
    let row: ConnectionRowData

    private var draft: Binding<ConnectionDraft> {
        Binding(
            get: { model.draft(row.key) },
            set: { model.drafts[row.key] = $0 })
    }

    var body: some View {
        DisclosureGroup {
            VStack(alignment: .leading, spacing: 8) {
                if let provider = row.provider {
                    Picker(
                        provider.title,
                        selection: Binding(
                            get: { Int(draft.wrappedValue.provider ?? provider.selected) },
                            set: { index in Task { await model.chooseProvider(row.key, index) } })
                    ) {
                        ForEach(Array(provider.labels.enumerated()), id: \.offset) { index, label in
                            Text(label).tag(index)
                        }
                    }
                }
                if let address = row.address {
                    TextField(address.title, text: Binding(
                        get: { draft.wrappedValue.addressEdited ? draft.wrappedValue.address : address.value },
                        set: { model.typeAddress($0, for: row.key) }))
                        .onSubmit { Task { await model.commitAddress(row.key) } }
                }
                if let key = row.keyField {
                    HStack {
                        // Never the saved key: the field starts empty, and a
                        // saved one only changes its prompt.
                        SecureField(key.title, text: draft.key)
                        Button(tr("Save")) { Task { await model.apply(key: row.key) } }
                    }
                }
                HStack {
                    Button(row.testLabel) { Task { await model.test(row.key) } }
                        .disabled(model.testing.contains(row.key))
                        .accessibilityLabel(row.testTitle)
                    if model.testing.contains(row.key) { ProgressView().controlSize(.small) }
                    if let line = model.lines[row.key] {
                        Text(line).font(.callout).foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled)
                    }
                }
            }
            .padding(.vertical, 4)
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.label)
                Text(row.subtitle).font(.callout).foregroundStyle(.secondary)
            }
        }
    }
}

/// What was found on this computer: local servers, coding tools and keys.
private struct FoundGroup: View {
    let model: AIConnectionsModel

    var body: some View {
        Section {
            if let found = model.found {
                if found.rows.isEmpty {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(found.nothingTitle)
                        Text(found.nothingLine).font(.callout).foregroundStyle(.secondary)
                    }
                }
                ForEach(Array(found.rows.enumerated()), id: \.offset) { index, row in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(row.label)
                            Text(row.subtitle).font(.callout).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button(row.useLabel) { Task { await model.use(found: index) } }
                            .disabled(!row.usable)
                            .accessibilityLabel(row.useName)
                    }
                }
            } else {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text(model.found?.looking ?? "")
                }
            }
        } header: {
            Text(model.found?.title ?? "")
        }
        .task { await model.look() }
    }
}
