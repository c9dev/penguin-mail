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
                    Section {
                        ForEach(mine, id: \.key) { MailboxLabel(row: $0) }
                    } header: {
                        AccountHeader(account: account)
                            .contextMenu {
                                if account.state == .needsReauth {
                                    Button(tr("Sign In Again…")) { model.signInAgain(account.id) }
                                }
                                if account.takesSharedMailboxes {
                                    Button(tr("Add Shared Mailbox…")) {
                                        model.addSharedMailbox(account.id)
                                    }
                                }
                                if account.hidesAddresses {
                                    Button(tr("Hide My Email…")) { model.hideMyEmail(account.id) }
                                }
                                if account.hasRules {
                                    Button(tr("Rules…")) { model.showRules(account.id) }
                                }
                                if account.hasAutoReply {
                                    Button(tr("Automatic Reply…")) { model.showAutoReply(account.id) }
                                }
                                AccountLookMenu(model: model, account: account.id)
                                if account.canSwitchToJmap {
                                    Button(tr("Switch to JMAP…")) { model.switchToJmap(account.id) }
                                }
                                if let banner = model.banners.first(where: {
                                    $0.account == account.id && $0.fix == .reviewCertificate
                                }) {
                                    Button(tr("Review Certificate")) { model.press(banner) }
                                }
                            }
                    }
                }
            }
        }
        .listStyle(.sidebar)
        // A bar, so the list scrolls under it behind the edge effect rather
        // than through the buttons.
        .safeAreaBar(edge: .bottom) {
            HStack {
                Button {
                    model.addAccount()
                } label: {
                    Image(systemName: "plus")
                }
                .buttonStyle(.borderless)
                .help(tr("Add Account"))
                .accessibilityLabel(tr("Add Account"))
                Spacer()
                SettingsLink {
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

/// An account's name, with a symbol and its line when it is not syncing
/// as it should. Rust words the line.
private struct AccountHeader: View {
    let account: AccountRow

    var body: some View {
        HStack(spacing: 4) {
            Text(account.name.isEmpty ? account.email : account.name)
            if let status = account.status {
                Spacer()
                Image(systemName: symbol(status.kind))
                    .foregroundStyle(status.kind == .warning ? Color.orange : .secondary)
                    .help(status.line)
                    .accessibilityLabel(status.line)
            }
        }
    }

    private func symbol(_ kind: StatusKindData) -> String {
        switch kind {
        case .warning: "exclamationmark.triangle"
        case .offline: "wifi.slash"
        case .keyring: "key"
        case .downloading: "arrow.down.circle"
        }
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
            case .muted: "speaker.slash"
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
        case .vips: "star"
        case .vip: "person"
        case .flagColor: "flag"
        case .outbox: "paperplane"
        case .scheduled: "clock"
        case .reminders: "alarm"
        case .followUp: "arrowshape.turn.up.left.2"
        case .smart: "gearshape"
        // The sidebar lists no search; the key names what the list shows.
        case .search: "magnifyingglass"
        }
    }
}

/// Name This Account…, Color and Remove Account… in an account's menu.
struct AccountLookMenu: View {
    let model: MainModel
    let account: Int64
    @State private var colors: [ColorChoice] = []

    var body: some View {
        Divider()
        Button(tr("Rename…")) { Task { await model.beginRename(account: account) } }
        Menu(tr("Color")) {
            ForEach(colors, id: \.index) { color in
                Button(color.name) { Task { await model.setColor(account: account, index: color.index) } }
            }
        }
        .task { colors = await model.colorChoices() }
        Divider()
        Button(tr("Remove Account…"), role: .destructive) {
            Task { await model.beginRemove(account: account) }
        }
    }
}
