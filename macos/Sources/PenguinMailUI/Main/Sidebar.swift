import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The mailboxes of every account at once, then of each account, as
/// Mail's source list: a header per account, a symbol per mailbox, and
/// the unread count trailing.
struct Sidebar: View {
    let model: MainModel

    var body: some View {
        List(selection: Binding(get: { model.mailbox }, set: { if let key = $0 { model.select(mailbox: key) } })) {
            let shared = model.mailboxes.filter { $0.key.account == nil }
            if !shared.isEmpty {
                Section(tr("Favorites")) {
                    ForEach(shared, id: \.key) { MailboxLabel(row: $0) }
                }
            }
            ForEach(model.accounts, id: \.id) { account in
                let mine = model.mailboxes.filter { $0.key.account == account.id }
                if !mine.isEmpty {
                    Section(account.name.isEmpty ? account.email : account.name) {
                        ForEach(mine, id: \.key) { MailboxLabel(row: $0) }
                    }
                }
            }
        }
        .listStyle(.sidebar)
        // A bar, so the list scrolls under it behind the edge effect rather
        // than through the buttons.
        .safeAreaBar(edge: .bottom) {
            HStack {
                Button(tr("Add Account…")) { model.handover.addAccount() }
                    .buttonStyle(.borderless)
                Spacer()
                Button {
                    model.handover.openPreferences(page: "")
                } label: {
                    Image(systemName: "gearshape")
                }
                .buttonStyle(.borderless)
                .help(tr("Preferences"))
                .accessibilityLabel(tr("Preferences"))
            }
            .padding(8)
        }
        .navigationTitle(tr("Mail"))
    }
}

private struct MailboxLabel: View {
    let row: MailboxRow

    var body: some View {
        Label {
            Text(row.title)
        } icon: {
            Image(systemName: symbol)
                .foregroundStyle(tint)
        }
        .badge(Int(row.unread))
        .tag(row.key)
    }

    /// Mail paints Flagged's flag orange; the rest take the accent.
    private var tint: Color {
        if case .unified(.flagged) = row.key { return .orange }
        if case .standard(_, .flagged) = row.key { return .orange }
        return .accentColor
    }

    private var symbol: String {
        switch row.key {
        case .unified(let box), .standard(_, let box):
            switch box {
            case .inbox: "tray"
            case .flagged: "flag"
            case .sent: "paperplane"
            case .drafts: "doc"
            }
        case .folder(_, let kind):
            switch kind {
            case .archive: "archivebox"
            case .junk: "xmark.bin"
            case .trash: "trash"
            case .allMail: "tray.full"
            }
        // Mail shows a Gmail label as a folder.
        case .label: "folder"
        // The sidebar lists no search; the key names what the list shows.
        case .search: "magnifyingglass"
        }
    }
}
