import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Customize Mailboxes: the favorites, with the mailboxes that are not,
/// then each group of rows with a box to show it and arrows to move it.
/// Rust lists every row and says which arrows work.
struct CustomizeMailboxesSheet: View {
    let model: MainModel
    let customize: Customize

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(tr("Customize Mailboxes")).font(.headline)
            if let data = customize.data {
                List {
                    Section(tr("Favorites")) {
                        ForEach(data.favorites, id: \.key) { favorite in
                            FavoriteLine(customize: customize, favorite: favorite)
                        }
                    }
                    Section(tr("Available Mailboxes")) {
                        ForEach(data.available, id: \.key) { choice in
                            HStack {
                                Text(choice.title)
                                if !choice.account.isEmpty { Text(choice.account).foregroundStyle(.secondary) }
                                Spacer()
                                Button(tr("Add to Favorites"), systemImage: "plus.circle") {
                                    Task { await customize.make(.favorite(key: choice.key)) }
                                }
                                .labelStyle(.iconOnly)
                                .buttonStyle(.borderless)
                            }
                        }
                    }
                    ForEach(data.groups, id: \.key) { group in
                        Section {
                            ForEach(group.rows, id: \.key) { row in
                                RowLine(customize: customize, group: group, row: row)
                            }
                        } header: {
                            Toggle(group.title, isOn: shown(group.key, group.shown))
                        }
                    }
                }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            HStack {
                Button(tr("Restore Defaults")) { Task { await customize.make(.restore) } }
                Spacer()
                Button(tr("Done")) { model.endCustomize() }.keyboardShortcut(.defaultAction).seasonFilled()
            }
        }
        .padding(20)
        .frame(width: 560, height: 640)
    }

    private func shown(_ key: String, _ on: Bool) -> Binding<Bool> {
        Binding(get: { on }, set: { value in Task { await customize.make(.show(key: key, shown: value)) } })
    }
}

private struct FavoriteLine: View {
    let customize: Customize
    let favorite: CustomizeFavoriteData
    @State private var name = ""

    var body: some View {
        HStack {
            Text(favorite.title)
            if !favorite.account.isEmpty { Text(favorite.account).foregroundStyle(.secondary) }
            Spacer()
            TextField("", text: $name, prompt: Text(tr("Favorite name")))
                .labelsHidden()
                .textFieldStyle(.roundedBorder)
                .frame(width: 140)
                .onSubmit { Task { await customize.make(.renameFavorite(key: favorite.key, name: name)) } }
                .accessibilityLabel(fill(tr("Name for {mailbox} in Favorites"), ["mailbox": favorite.title]))
            Arrows(
                title: favorite.title, canUp: favorite.canUp, canDown: favorite.canDown,
                move: { up in Task { await customize.make(.moveFavorite(key: favorite.key, up: up)) } })
            Button(tr("Remove from Favorites"), systemImage: "minus.circle") {
                Task { await customize.make(.unfavorite(key: favorite.key)) }
            }
            .labelStyle(.iconOnly)
            .buttonStyle(.borderless)
        }
        .onAppear { name = favorite.name }
    }
}

private struct RowLine: View {
    let customize: Customize
    let group: CustomizeGroupData
    let row: CustomizeRowData

    var body: some View {
        HStack {
            Toggle(
                row.title,
                isOn: Binding(
                    get: { row.shown },
                    set: { value in Task { await customize.make(.show(key: row.key, shown: value)) } }))
            Spacer()
            Arrows(title: row.title, canUp: row.canUp, canDown: row.canDown, move: { up in Task { await customize.make(edit(up)) } })
        }
    }

    private func edit(_ up: Bool) -> CustomizeChange {
        switch group.key {
        case "section:smart": .moveSmart(id: String(row.key.dropFirst("smart:".count)), up: up)
        case "section:accounts": .moveAccount(email: String(row.key.dropFirst("account:".count)), up: up)
        default: .moveMailbox(key: row.key, up: up)
        }
    }
}

/// Move Up and Move Down, each named for the row it moves.
private struct Arrows: View {
    let title: String
    let canUp: Bool
    let canDown: Bool
    let move: (Bool) -> Void

    var body: some View {
        Button(fill(tr("Move {button} Up"), ["button": title]), systemImage: "chevron.up") { move(true) }
            .disabled(!canUp)
            .labelStyle(.iconOnly)
            .buttonStyle(.borderless)
        Button(fill(tr("Move {button} Down"), ["button": title]), systemImage: "chevron.down") { move(false) }
            .disabled(!canDown)
            .labelStyle(.iconOnly)
            .buttonStyle(.borderless)
    }
}
