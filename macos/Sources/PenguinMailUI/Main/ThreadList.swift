import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The conversations of the mailbox on screen.
struct ThreadList: View {
    let model: MainModel

    var body: some View {
        List(selection: Binding(get: { model.selection }, set: { model.select(thread: $0) })) {
            ForEach(model.rows, id: \.key) { row in
                ThreadRowView(row: row, look: model.listLook, faces: model.faces, showsFace: model.showsAvatarColumn)
                    .tag(row.key)
                    .onAppear {
                        if row.key == model.rows.last?.key { model.loadMore() }
                    }
            }
        }
        // A double-click or Return opens the conversation in a window of
        // its own, and so does the row's menu. The menu acts on the row
        // clicked, which a right-click does not select, as in Mail.
        .contextMenu(forSelectionType: ThreadKey.self) { keys in
            if let key = keys.first {
                RowMenuItems(model: model, key: key)
            }
        } primaryAction: { keys in
            if let key = keys.first { model.openInWindow(key) }
        }
        .listStyle(.inset)
        .alternatingRowBackgrounds(.disabled)
        .overlay {
            switch model.listState {
            case .loading where model.rows.isEmpty:
                ProgressView(tr("Loading…"))
            case .failed(let reason):
                VStack {
                    Text(reason)
                    Button(tr("Try Again")) { model.reload() }
                }
            default:
                EmptyView()
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            // One line per account that needs the person, and the button
            // that acts on it. Rust words both.
            if !model.banners.isEmpty {
                VStack(spacing: 0) {
                    ForEach(model.banners, id: \.account) { banner in
                        HStack {
                            Label(banner.title, systemImage: "exclamationmark.triangle")
                                .foregroundStyle(.secondary)
                            Spacer()
                            Button(banner.button) { model.press(banner) }
                        }
                        .padding(8)
                        .background(.bar)
                    }
                }
            }
        }
        .navigationTitle(model.listTitle)
    }
}

/// The entries of one row's menu.
private struct RowMenuItems: View {
    let model: MainModel
    let key: ThreadKey

    var body: some View {
        let row = model.row(key)
        ForEach(Array(RowMenu.entries.enumerated()), id: \.offset) { _, entry in
            if let title = entry.title(flagged: row?.flagged == true, unread: row?.unread == true) {
                Button(title) { Task { await RowMenu.run(entry, on: key, in: model) } }
            } else {
                Divider()
            }
        }
    }
}
