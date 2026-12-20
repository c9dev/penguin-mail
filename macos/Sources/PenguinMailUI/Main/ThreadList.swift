import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The conversations of the mailbox on screen.
struct ThreadList: View {
    let model: MainModel

    var body: some View {
        List(selection: Binding(get: { model.selected }, set: { model.select(many: $0) })) {
            ForEach(model.rows, id: \.key) { row in
                ThreadRowView(row: row, look: model.listLook, faces: model.faces, showsFace: model.showsAvatarColumn)
                    .tag(row.key)
                    .draggable(DraggedThreads(model.dragged(row.key)))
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
            guard let key = keys.first else { return }
            // In Drafts a draft opens to be written; elsewhere the
            // conversation opens to be read.
            if model.showsDrafts {
                Task { await model.editDraft(key) }
            } else {
                model.openInWindow(key)
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            if let bar = model.categoryBar { CategoryBar(model: model, bar: bar) }
        }
        .onExitCommand { model.select(many: []) }
        .listStyle(.inset)
        .alternatingRowBackgrounds(.disabled)
        .overlay {
            switch model.listState {
            case .loading where model.rows.isEmpty:
                ProgressView(tr("Loading…"))
            case .loaded where model.rows.isEmpty:
                if let empty = model.header?.empty {
                    ContentUnavailableView(
                        empty.title, systemImage: ListSymbols.symbol(forEmpty: empty.icon),
                        description: empty.description.isEmpty ? nil : Text(empty.description))
                }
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
            // The subtitle, filter and sort, then one line per account that
            // needs the person and the button that acts on it. Rust words
            // them all.
            VStack(spacing: 0) {
                ListHeaderView(model: model)
                ForEach(model.storageBands, id: \.account) { band in
                    StorageBandView(
                        band: band, review: { model.reviewStorage(band) },
                        hide: { model.hideStorageBand(band) })
                }
                if !model.banners.isEmpty {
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
        let flags = model.flags(for: key)
        ForEach(Array(RowMenu.entries.enumerated()), id: \.offset) { _, entry in
            if entry.isDivider {
                Divider()
            } else if entry == .flagColors {
                Menu(tr("Flag Color")) { FlagColorItems(model: model, key: key) }
            } else if let title = entry.title(flagged: flags.flagged, unread: flags.unread, in: model) {
                Button(title) { Task { await RowMenu.run(entry, on: key, in: model) } }
            }
        }
    }
}
