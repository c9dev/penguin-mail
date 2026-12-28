import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The conversations of the mailbox on screen.
struct ThreadList: View {
    let model: MainModel

    var body: some View {
        let (look, faces, showsFace, last) = (model.listLook, model.faces, model.showsAvatarColumn, model.rows.last?.key)
        List(selection: Binding(get: { model.selected }, set: { model.select(many: $0) })) {
            ForEach(model.rows, id: \.key) { row in
                ListRow(model: model, row: row, look: look, faces: faces, showsFace: showsFace, last: row.key == last)
                    .tag(row.key)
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
                    if empty.inbox, let dress = model.season.dress {
                        SeasonPage(
                            dress: dress, words: dress.zero, title: .title3.weight(.heavy),
                            bursts: model.season.bursts, takeBurst: { model.season.takeBurst() })
                    } else {
                    ContentUnavailableView(
                        empty.title, systemImage: ListSymbols.symbol(forEmpty: empty.icon),
                        description: empty.description.isEmpty ? nil : Text(empty.description))
                    }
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
        // Under the header, over the rows, as the pull goes on.
        .overlay(alignment: .top) {
            if let pull = model.pull.shown { PullIndicator(pull: pull) }
        }
        .background { PullWatcher(pull: model.pull, enabled: model.listLook?.pullToCheck == true) }
        .safeAreaInset(edge: .top, spacing: 0) {
            // The subtitle, filter and sort, then one line per account that
            // needs the person and the button that acts on it. Rust words
            // them all.
            VStack(spacing: 0) {
                ListHeaderView(model: model)
                if let line = model.followUpBanner {
                    FollowUpBannerView(
                        line: line, review: { model.reviewFollowUps() }, hide: { model.hideFollowUpBanner() })
                }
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
                                .lineLimit(1...5)
                                .help(banner.title)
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

/// One row with what it does: dragged, and asking for more rows once the
/// last comes into view. Its inputs are values and the models, compared by
/// identity, so a change elsewhere in the list (the selection, one row read)
/// leaves the other rows alone. The closures live in its body: a closure
/// built in the list's body is new each time, so SwiftUI took every row
/// for changed and redrew them all, which made a list of hundreds of rows
/// slow to pick a conversation in.
private struct ListRow: View {
    let model: MainModel
    let row: ThreadRow
    let look: ListLookData?
    let faces: Faces
    let showsFace: Bool
    let last: Bool

    /// The pointer is over the row, which then shows its buttons.
    @State private var pointed = false

    var body: some View {
        ThreadRowView(
            row: row, look: look, faces: faces, showsFace: showsFace, hasTask: model.hasTask(row.key),
            pointed: pointed, press: { button in Task { await model.pressRow(row.key, button) } })
            .onHover { pointed = $0 }
            .draggable(SidebarDrop.threads(DraggedThreads(model.dragged(row.key))))
            .onAppear {
                if last { model.loadMore() }
            }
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
        if !model.menu.messageActions.isEmpty {
            Divider()
            ForEach(model.menu.messageActions, id: \.self) { name in
                Button(name) { Task { await model.runMessageAction(name, on: key) } }
            }
        }
    }
}
