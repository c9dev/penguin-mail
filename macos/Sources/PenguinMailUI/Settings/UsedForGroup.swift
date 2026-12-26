import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What each feature runs on: a connection from a picker, and a model
/// named in a field or picked from the connection's own list.
struct UsedForGroup: View {
    let model: AIConnectionsModel

    var body: some View {
        if let used = model.usedFor {
            Section {
                ForEach(used.rows, id: \.key) { row in
                    UseRow(model: model, row: row)
                }
            } header: {
                Text(used.title)
            } footer: {
                Text(used.description)
            }
        }
    }
}

private struct UseRow: View {
    let model: AIConnectionsModel
    let row: UseRowData
    @State private var model_ = ""
    @State private var listing = false
    @State private var query = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.title)
                Text(row.description).font(.callout).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Picker(
                row.connectionTitle,
                selection: Binding(
                    get: { Int(row.selected) },
                    set: { index in Task { await model.chooseUse(row.key, index) } })
            ) {
                ForEach(Array(row.connections.enumerated()), id: \.offset) { index, label in
                    Text(label).tag(index)
                }
            }
            if row.showsModel {
                HStack {
                    TextField(row.modelTitle, text: $model_)
                        .onSubmit { Task { await model.chooseModel(row.key, model_) } }
                        .onAppear { model_ = row.model }
                        .onChange(of: row.model) { _, now in model_ = now }
                    Button {
                        listing = true
                    } label: {
                        Image(systemName: "chevron.up.chevron.down")
                    }
                    .accessibilityLabel(row.pickerTitle)
                    .help(row.pickerTitle)
                    .popover(isPresented: $listing) { list }
                }
            }
        }
        .padding(.vertical, 2)
    }

    private var list: some View {
        VStack(alignment: .leading, spacing: 6) {
            let picker = model.pickers[row.key]
            if picker?.searchable == true {
                TextField(row.searchTitle, text: $query).textFieldStyle(.roundedBorder)
            }
            if let picker {
                ScrollView {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(picker.rows.filter(matches), id: \.id) { pick in
                            Button {
                                listing = false
                                Task { await model.chooseModel(row.key, pick.id) }
                            } label: {
                                PickRow(pick: pick)
                            }
                            .buttonStyle(.plain)
                            .accessibilityAddTraits(pick.chosen ? .isSelected : [])
                        }
                    }
                }
                .frame(maxHeight: 240)
                if let note = picker.note { Text(note).font(.caption).foregroundStyle(.secondary) }
            } else {
                ProgressView().controlSize(.small)
            }
        }
        .padding(12)
        .frame(width: 320)
        .task { await model.loadModels(row.key) }
    }

    private func matches(_ pick: PickRowData) -> Bool {
        query.isEmpty || pick.name.localizedCaseInsensitiveContains(query)
            || pick.id.localizedCaseInsensitiveContains(query)
    }
}

/// One model in a connection's list. A model the provider names as an
/// alias of another, such as "latest", carries a small "alias" mark, as the
/// GTK row does.
struct PickRow: View {
    let pick: PickRowData

    /// The mark after the name, or nil for a model of its own.
    static func mark(_ pick: PickRowData) -> String? {
        pick.alias ? tr("alias") : nil
    }

    var body: some View {
        HStack {
            Image(systemName: "checkmark").opacity(pick.chosen ? 1 : 0)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 0) {
                Text(pick.name)
                if let subtitle = pick.subtitle {
                    Text(subtitle).font(.caption).foregroundStyle(.secondary)
                }
            }
            Spacer()
            if let mark = Self.mark(pick) {
                Text(mark).font(.caption).foregroundStyle(.secondary)
            }
        }
        .contentShape(Rectangle())
    }
}
