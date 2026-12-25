import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The model menu: the connection's models, a search field, the model in
/// use marked, a note while the list loads or when it could not be read,
/// and the way to Settings.
struct ModelMenu: View {
    let model: AssistantModel
    let words: AssistantWords
    let close: () -> Void
    @State private var query = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextField(words.searchName, text: $query)
                .textFieldStyle(.roundedBorder)
                .accessibilityLabel(words.searchName)
            if let menu = model.modelMenu {
                Text(menu.heading).font(.caption).foregroundStyle(.secondary)
                ScrollView {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(menu.rows, id: \.id) { row in
                            Button {
                                model.chooseModel(row.id)
                                close()
                            } label: {
                                HStack {
                                    Image(systemName: "checkmark").opacity(row.chosen ? 1 : 0)
                                        .accessibilityHidden(true)
                                    Text(row.caption)
                                    Spacer()
                                }
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityAddTraits(row.chosen ? .isSelected : [])
                        }
                    }
                }
                .frame(maxHeight: 260)
                if let note = menu.note {
                    Text(note).font(.caption).foregroundStyle(.secondary)
                }
            } else {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text(words.waitingNote).font(.caption).foregroundStyle(.secondary)
                }
            }
            Divider()
            Button(tr("Manage in Settings")) {
                close()
                model.openSettings?()
            }
            .buttonStyle(.link)
        }
        .padding(12)
        .frame(width: 320)
        .task { await model.loadModels() }
        .onChange(of: query) { _, now in Task { await model.loadModels(query: now) } }
    }
}
