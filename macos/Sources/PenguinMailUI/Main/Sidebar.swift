import PenguinMailFFI
import SwiftUI

/// The mailboxes of every account at once, then of each account.
struct Sidebar: View {
    let model: MainModel

    var body: some View {
        List(selection: Binding(get: { model.mailbox }, set: { if let key = $0 { model.select(mailbox: key) } })) {
            let shared = model.mailboxes.filter { $0.key.account == nil }
            if !shared.isEmpty {
                Section {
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
        .safeAreaInset(edge: .bottom) {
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
        HStack {
            Label(row.title, systemImage: symbol)
            Spacer()
            if row.unread > 0 {
                Text(row.unread, format: .number)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
            }
        }
        .tag(row.key)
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
        case .label: "tag"
        }
    }
}
