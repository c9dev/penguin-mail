import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What stands over the list: the subtitle Rust words, the filter and the
/// sort. A list a server orders greys the sort out and says why.
struct ListHeaderView: View {
    let model: MainModel
    @State private var words = listWords()
    @State private var filtering = false

    var body: some View {
        HStack(spacing: 8) {
            if let subtitle = model.header?.subtitle {
                Text(subtitle).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: 0)
            Button { filtering.toggle() } label: {
                Image(systemName: filterActive ? "line.3.horizontal.decrease.circle.fill" : "line.3.horizontal.decrease.circle")
            }
            .buttonStyle(.borderless)
            .help(filterActive ? words.filterActiveTitle : words.filterTitle)
            .accessibilityLabel(filterActive ? words.filterActiveTitle : words.filterTitle)
            .popover(isPresented: $filtering) { FilterPopover(model: model, words: words) }
            Menu {
                SortMenuItems(model: model, words: words)
            } label: {
                Image(systemName: "arrow.up.arrow.down")
            }
            .menuStyle(.borderlessButton)
            .fixedSize()
            .disabled(model.header?.sorted == false)
            .help(model.header?.sorted == false ? words.cannotSort : words.sortTitle)
            .accessibilityLabel(words.sortTitle)
            .accessibilityHint(model.header?.sorted == false ? words.cannotSort : "")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(.bar)
    }

    private var filterActive: Bool {
        model.filter.unread || model.filter.flagged || model.filter.attachments
    }
}

private struct FilterPopover: View {
    let model: MainModel
    let words: ListWords

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Toggle(words.unreadOnly, isOn: binding(\.unread))
            Toggle(words.flaggedOnly, isOn: binding(\.flagged))
            Toggle(words.withAttachments, isOn: binding(\.attachments))
            Text(words.matchAll).font(.caption).foregroundStyle(.secondary)
            Button(words.clearFilters) {
                model.setFilter(ListFilterData(unread: false, flagged: false, attachments: false))
            }
        }
        .padding(12)
    }

    private func binding(_ path: WritableKeyPath<ListFilterData, Bool>) -> Binding<Bool> {
        Binding(
            get: { model.filter[keyPath: path] },
            set: {
                var next = model.filter
                next[keyPath: path] = $0
                model.setFilter(next)
            })
    }
}

/// The field, then the order: Rust names both and the two orders of each.
private struct SortMenuItems: View {
    let model: MainModel
    let words: ListWords

    var body: some View {
        let current = model.listLook?.sort ?? SortData(by: .date, reversed: false)
        Picker(words.sortBy, selection: Binding(get: { current.by }, set: { model.setSort(SortData(by: $0, reversed: current.reversed)) })) {
            ForEach(words.fields, id: \.by) { field in Text(field.name).tag(field.by) }
        }
        .pickerStyle(.inline)
        if let field = words.fields.first(where: { $0.by == current.by }) {
            Picker(words.order, selection: Binding(get: { current.reversed }, set: { model.setSort(SortData(by: current.by, reversed: $0)) })) {
                Text(field.first).tag(false)
                Text(field.second).tag(true)
            }
            .pickerStyle(.inline)
        }
    }
}

/// Rust names an empty list's icon for GTK's icon theme; SF Symbols have
/// their own.
enum ListSymbols {
    static func symbol(forEmpty icon: String) -> String {
        switch icon {
        case "penguin-mail-inbox-symbolic": "tray"
        case "mail-send-symbolic", "penguin-mail-outgoing-symbolic": "paperplane"
        case "system-search-symbolic", "folder-saved-search-symbolic": "magnifyingglass"
        case "starred-symbolic", "penguin-mail-flag-symbolic": "flag"
        case "document-edit-symbolic": "square.and.pencil"
        case "audio-volume-muted-symbolic": "bell.slash"
        case "user-trash-symbolic": "trash"
        case "penguin-mail-tag-symbolic": "tag"
        case "penguin-mail-archive-symbolic": "archivebox"
        case "penguin-mail-all-mail-symbolic": "tray.full"
        case "mail-reply-sender-symbolic": "arrowshape.turn.up.left"
        case "mail-mark-junk-symbolic": "xmark.bin"
        case "alarm-symbolic": "alarm"
        default: "tray"
        }
    }
}
