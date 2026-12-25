import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The middle column: the people of the list Rust chose, or the words
/// Rust puts in place of rows. Rust numbers the rows and keeps the
/// selection; this draws them and says which one was picked.
struct ContactList: View {
    let model: ContactsModel
    let palette: [String]

    var body: some View {
        Group {
            if let list = model.list {
                if let status = list.status {
                    ContactStatus(status: status, model: model)
                } else {
                    List(
                        selection: Binding(
                            get: {
                                model.marked.isEmpty
                                    ? Set(list.selected.map { [$0] } ?? []) : model.marked
                            },
                            set: { model.choose($0) })
                    ) {
                        ForEach(list.rows, id: \.id) { row in
                            ContactRow(row: row, palette: palette).tag(row.id)
                                .contextMenu {
                                    if row.kind == .person {
                                        Button(tr("Delete"), role: .destructive) {
                                            model.delete(row: row.id)
                                        }
                                    }
                                }
                        }
                    }
                    .onDeleteCommand { model.deleteSelection() }
                }
            } else {
                Color.clear
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) { UndoLane(model: model) }
        .navigationTitle(model.list?.title ?? tr("Contacts"))
        .navigationSubtitle(model.list?.sub ?? "")
    }
}

/// The words in place of rows: nothing here yet, or an account that is
/// off, with Turn On for it.
struct ContactStatus: View {
    let status: ContactStatusData
    let model: ContactsModel

    var body: some View {
        VStack(spacing: 8) {
            Text(status.title).font(.headline).multilineTextAlignment(.center)
            Text(status.text)
                .font(.callout).foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            if let account = status.turnOn {
                Button(tr("Turn On")) { Task { await model.turnOn(account) } }
                    .buttonStyle(.borderedProminent).seasonFilled()
                    .padding(.top, 4)
            }
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
    }
}
