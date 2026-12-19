import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The left column: Rust's lists with their counts, the groups, and each
/// account with whether its contacts are on. Rust says what each row is
/// called and counts; this draws them and says which one was picked.
struct ContactsSidebar: View {
    let model: MainModel

    var body: some View {
        let contacts = model.contacts
        let palette = model.listLook?.palette ?? []
        List(
            selection: Binding(
                get: { contacts.list?.listId },
                set: { id in
                    if let id { Task { await contacts.show(list: id) } }
                })
        ) {
            if let sidebar = contacts.sidebar {
                Section {
                    ForEach(sidebar.lists, id: \.id) { line in
                        HStack {
                            Text(line.title)
                            Spacer()
                            Text("\(line.count)").foregroundStyle(.secondary).monospacedDigit()
                        }
                        .tag(line.id)
                        .help(line.tip)
                        .accessibilityElement(children: .combine)
                        .accessibilityLabel("\(line.title), \(line.count)")
                    }
                }
                if !sidebar.groups.isEmpty {
                    Section(tr("Groups")) {
                        ForEach(sidebar.groups, id: \.id) { group in
                            HStack {
                                Text(group.title)
                                Spacer()
                                Text("\(group.count)").foregroundStyle(.secondary).monospacedDigit()
                            }
                            .tag(group.id)
                            .accessibilityElement(children: .combine)
                            .accessibilityLabel("\(group.title), \(group.count)")
                        }
                    }
                }
                Section(tr("Accounts")) {
                    ForEach(sidebar.accounts, id: \.id) { account in
                        HStack(spacing: 6) {
                            AccountChip(chip: account.chip, palette: palette)
                            Spacer()
                            if let word = account.word {
                                Text(word).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        .tag(account.id)
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel(account.spoken)
                        .contextMenu {
                            if account.state == .off {
                                Button(tr("Turn On Contacts")) {
                                    Task { await contacts.turnOn(account.account) }
                                }
                            } else if account.canTurnOff {
                                Button(tr("Turn Off Contacts…")) {
                                    Task { await contacts.askTurnOff(account.account) }
                                }
                            }
                        }
                    }
                }
            }
        }
        .safeAreaBar(edge: .top) { SpaceSwitchView(spaces: model.spaces) }
        .safeAreaBar(edge: .bottom) { SidebarFoot(model: model) }
    }
}
