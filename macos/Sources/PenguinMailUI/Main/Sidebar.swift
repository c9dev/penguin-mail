import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The sections Rust lists, then each account's block, as Mail's source
/// list: a heading per account that opens and closes, a symbol per
/// mailbox, and the unread count trailing. Rust chooses the rows, their
/// order, their nesting and their words; this draws them.
struct Sidebar: View {
    let model: MainModel
    @State private var tall = true

    var body: some View {
        SidebarList(model: model)
        .spaceSwitch(model.spaces)
        .safeAreaBar(edge: .bottom) { SidebarFoot(model: model, penguin: tall) }
        .onGeometryChange(for: Bool.self) { $0.size.height >= seasonCorner().tallEnough } action: { tall = $0 }
        .navigationTitle(tr("Mail"))
    }
}

/// Add Account and Preferences, under either sidebar.
struct SidebarFoot: View {
    let model: MainModel
    /// Whether the season's penguin stands on the card: in the mail
    /// sidebar, while it is tall enough.
    var penguin = false
    @Environment(\.seasonText) private var seasonText

    var body: some View {
        VStack(spacing: 0) {
            if let card = model.next.card {
                if penguin, let dress = model.season.dress {
                    SeasonCorner(dress: dress)
                }
                NextEventCard(model: model.next, card: card)
                    .padding(.top, penguin && model.season.dress != nil ? 0 : 8)
            }
            buttons.tint(seasonText)
        }
    }

    private var buttons: some View {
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
}

/// What an account's heading offers on a right click: the items Rust
/// lists, then the ones only the Mac window can raise.
struct AccountContextMenu: View {
    let model: MainModel
    let account: AccountRow

    var body: some View {
        if let items = model.menus.headings[account.id] {
            MenuItems(
                items: items,
                skipping: []
            ) { item, color in
                Task { await choose(item, color: color) }
            }
        }
        if account.takesSharedMailboxes {
            Button(tr("Add Shared Mailbox…")) { model.addSharedMailbox(account.id) }
        }
        if let banner = model.banners.first(where: {
            $0.account == account.id && $0.fix == .reviewCertificate
        }) {
            Button(tr("Review Certificate")) { model.press(banner) }
        }
    }

    private func choose(_ item: MenuItemData, color: UInt32?) async {
        switch item.id {
        case .rename: await model.beginRename(account: account.id)
        case .color:
            if let color { await model.setColor(account: account.id, index: color) }
        case .removeAccount: await model.beginRemove(account: account.id)
        case .signInAgain: model.signInAgain(account.id)
        case .switchToJmap: model.switchToJmap(account.id)
        case .automaticReply: model.showAutoReply(account.id)
        case .rules: model.showRules(account.id)
        case .hideMyEmail: model.hideMyEmail(account.id)
        case .signature: model.showAccount(account.id)
        default: await model.menus.choose(item, heading: account.id)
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

/// The list itself, without the bar of buttons under it.
struct SidebarList: View {
    let model: MainModel

    var body: some View {
        List(selection: Binding(get: { model.mailbox }, set: { if let key = $0 { selectKey(key) } })) {
            ForEach(model.sidebar?.sections ?? [], id: \.title) { section in
                Section(section.title) {
                    ForEach(section.rows, id: \.key) { SidebarRowView(model: model, row: $0, base: 0) }
                }
            }
            ForEach(model.sidebar?.accounts ?? [], id: \.heading.account) { block in
                Section(isExpanded: expansion(of: block.heading)) {
                    ForEach(block.rows, id: \.key) { SidebarRowView(model: model, row: $0, base: 1) }
                } header: {
                    AccountHeading(model: model, block: block)
                }
            }
        }
        .listStyle(.sidebar)
    }

    private func selectKey(_ key: MailboxKey) {
        let all = (model.sidebar?.sections.flatMap(\.rows) ?? []) + (model.sidebar?.accounts.flatMap(\.rows) ?? [])
        if let row = all.first(where: { $0.key == key }) {
            model.select(row: row)
        } else {
            model.select(mailbox: key)
        }
    }

    private func expansion(of heading: AccountHeadingData) -> Binding<Bool> {
        Binding(
            get: { model.isExpanded(heading) },
            set: { model.expanded[heading.account] = $0 })
    }
}

/// One row: its symbol in the label's own color when it has one, the
/// title, and the count Rust gives, with the words a screen reader says.
struct SidebarRowView: View {
    @Environment(\.accentText) private var accentText
    let model: MainModel
    let row: SidebarRowData
    /// The depth of the shallowest row of the section, which sits flush.
    let base: UInt32

    var body: some View {
        Label {
            HStack(spacing: 4) {
                Text(row.title)
                if row.muted {
                    Image(systemName: "bell.slash")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .help(tr("Notifications muted"))
                        .accessibilityHidden(true)
                }
            }
        } icon: {
            Image(systemName: IconSymbols.symbol(row.icon))
                .foregroundStyle(tint)
        }
        .padding(.leading, CGFloat(row.depth > base ? row.depth - base : 0) * 12)
        .badge(row.count.map { Text($0.shown) } ?? Text(""))
        .tag(row.key)
        .selectionDisabled(!row.selectable)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(row.spoken)
        .accessibilityHint(row.count?.help ?? "")
        .help(row.count?.help ?? "")
        .modifier(RowMenuModifier(model: model, key: row.key))
        .modifier(LabelDrag(key: row.key))
        .dropDestination(for: DraggedLabel.self) { dropped, _ in
            guard case .label(let account, let target) = row.key else { return false }
            let moved = dropped.filter { $0.account == account && !$0.id.isEmpty }
            guard !moved.isEmpty else { return false }
            Task { for one in moved { await model.organize.drop(account: account, id: one.id, on: target) } }
            return true
        }
        .dropDestination(for: DraggedThreads.self) { dropped, _ in
            guard row.selectable else { return false }
            let keys = dropped.flatMap(\.threads)
            Task { await model.drop(keys, on: row.key) }
            return true
        }
    }

    private var tint: Color {
        if row.warning { return .orange }
        if let hex = row.color { return Color(hex: hex) }
        return accentText
    }
}

/// An account's dot and name, its unread count while it is closed, and a
/// symbol with its line when it is not syncing as it should. Rust words
/// each. The dot is the one the rows of All Inboxes wear for the account.
struct AccountHeading: View {
    let model: MainModel
    let block: AccountBlockData

    var body: some View {
        let account = model.accounts.first { $0.id == block.heading.account }
        HStack(spacing: 4) {
            Circle()
                .fill(Color(hex: block.heading.color))
                .frame(width: 8, height: 8)
                .padding(.trailing, 2)
                .accessibilityHidden(true)
            Text(block.heading.title)
            if !model.isExpanded(block.heading), block.heading.unread > 0 {
                Text("\(block.heading.unread)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            if let status = account?.status {
                Spacer()
                Image(systemName: symbol(status.kind))
                    .foregroundStyle(status.kind == .warning ? Color.orange : .secondary)
                    .help(status.line)
                    .accessibilityLabel(status.line)
            }
        }
        .help(block.heading.tooltip)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(block.heading.spoken)
        .contextMenu {
            if let account {
                AccountContextMenu(model: model, account: account)
            }
        }
        .task(id: model.sidebar) { await model.menus.load(heading: block.heading.account) }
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

/// GTK's icon names, which Rust sends, as the symbols Mail draws.
enum IconSymbols {
    static func symbol(_ name: String) -> String {
        switch name {
        case "penguin-mail-inbox-symbolic": "tray"
        case "penguin-mail-flag-symbolic": "flag"
        case "starred-symbolic": "star"
        case "mail-send-symbolic": "paperplane"
        case "document-edit-symbolic": "doc"
        case "audio-volume-muted-symbolic": "speaker.slash"
        case "penguin-mail-archive-symbolic": "archivebox"
        case "mail-mark-junk-symbolic": "xmark.bin"
        case "user-trash-symbolic": "trash"
        case "penguin-mail-all-mail-symbolic": "tray.full"
        case "penguin-mail-outgoing-symbolic": "tray.and.arrow.up"
        case "dialog-warning-symbolic": "exclamationmark.triangle"
        case "penguin-mail-outbox-symbolic": "clock.arrow.circlepath"
        case "alarm-symbolic": "alarm"
        case "appointment-soon-symbolic": "flag.badge.ellipsis"
        case "folder-saved-search-symbolic": "gearshape"
        case "penguin-mail-ct-person-symbolic": "person"
        case "penguin-mail-tag-symbolic": "tag"
        case "system-search-symbolic": "magnifyingglass"
        case "folder-symbolic": "folder"
        default: "tray"
        }
    }
}

/// Makes a label's row draggable, to nest it under another.
struct LabelDrag: ViewModifier {
    let key: MailboxKey

    @ViewBuilder func body(content: Content) -> some View {
        if case .label(let account, let id) = key {
            content.draggable(DraggedLabel(account: account, id: id))
        } else {
            content
        }
    }
}
