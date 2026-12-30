import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Accounts: the defaults, then each account as a section that opens to its
/// signature, addresses, servers, contacts and calendar. Rust builds every
/// line; the order of the accounts moves one place at a time.
struct AccountsSettings: View {
    @Bindable var model: SettingsModel

    var body: some View {
        Form {
            if let list = model.accountsList {
                Section(list.defaultsTitle) {
                    DefaultPicker(
                        picker: list.general,
                        choose: { index in Task { await model.setDefault(task: nil, index) } })
                    Toggle(
                        list.useForAllTitle,
                        isOn: Binding(
                            get: { list.useForAll },
                            set: { on in Task { await model.setUseForAll(on) } })
                    )
                    .disabled(!list.useForAllEnabled)
                }
                Section {
                    ForEach(Array(list.tasks.enumerated()), id: \.offset) { number, picker in
                        DefaultPicker(
                            picker: picker,
                            choose: { index in
                                Task { await model.setDefault(task: UInt32(number), index) }
                            })
                    }
                } header: {
                    Text(list.tasksTitle)
                }
                .disabled(!list.tasksEnabled)
                Section {
                    if let empty = list.empty {
                        Text(list.emptyTitle).font(.headline)
                        Text(empty).foregroundStyle(.secondary)
                    }
                    ForEach(list.rows, id: \.id) { row in
                        AccountSection(model: model, row: row)
                    }
                } header: {
                    Text(list.title)
                } footer: {
                    Text(list.description)
                }
            }
        }
        .formStyle(.grouped)
        .task { await model.load(.accounts) }
        .sheet(item: $model.sender) { draft in SenderSheet(model: model, draft: draft) }
        .sheet(item: $model.senderSignature) { draft in
            SenderSignatureSheet(model: model, draft: draft)
        }
        .sheet(
            item: Binding(
                get: { model.typedServers }, set: { if $0 == nil { model.closeTypedServers() } })
        ) { typed in
            TypedServersSheet(model: typed)
        }
    }
}

private struct DefaultPicker: View {
    let picker: PickerData
    let choose: (UInt32) -> Void

    var body: some View {
        LabeledRow(title: picker.title, line: picker.explain) {
            Picker(
                picker.title,
                selection: Binding(
                    get: { Int(picker.selected) }, set: { choose(UInt32($0)) })
            ) {
                ForEach(Array(picker.labels.enumerated()), id: \.offset) { index, label in
                    Text(label).tag(index)
                }
            }
            .labelsHidden()
            .fixedSize()
        }
        .disabled(!picker.enabled)
    }
}

/// One account: its row with the moves, and what opens under it.
private struct AccountSection: View {
    @Bindable var model: SettingsModel
    let row: AccountListRow
    @State private var signature = ""

    private var open: Binding<Bool> {
        Binding(
            get: { model.selectedAccount == row.id },
            set: { on in Task { await model.open(account: on ? row.id : nil) } })
    }

    var body: some View {
        DisclosureGroup(isExpanded: open) {
            if let page = model.accountPages[row.id] {
                AccountDetails(model: model, page: page, signature: $signature)
                    .onAppear { signature = page.signature }
                    .onChange(of: signature) { _, text in
                        guard text != page.signature else { return }
                        model.typeSignature(row.id, text)
                    }
                    // The server's signature may arrive under an open page.
                    .onChange(of: page.signature) { old, new in
                        if signature == old { signature = new }
                    }
            }
        } label: {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.email)
                    if !row.preview.isEmpty {
                        Text(row.preview).font(.callout).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                Spacer()
                Button { Task { await model.moveAccount(row.id, step: -1) } } label: {
                    Image(systemName: "chevron.up")
                }
                .buttonStyle(.borderless)
                .disabled(!row.canMoveUp)
                .accessibilityLabel(row.moveUpName)
                .help(row.moveUpName)
                Button { Task { await model.moveAccount(row.id, step: 1) } } label: {
                    Image(systemName: "chevron.down")
                }
                .buttonStyle(.borderless)
                .disabled(!row.canMoveDown)
                .accessibilityLabel(row.moveDownName)
                .help(row.moveDownName)
                if let look = model.looks[row.id] {
                    Menu {
                        Button(tr("Rename…")) { Task { await model.sheets.beginRename(account: row.id) } }
                        Menu(tr("Color")) {
                            ForEach(look.colors, id: \.index) { color in
                                Button(color.name) { Task { await model.sheets.setColor(account: row.id, index: color.index) } }
                            }
                        }
                        Divider()
                        Button(tr("Remove Account…"), role: .destructive) {
                            Task { await model.sheets.beginRemove(account: row.id) }
                        }
                    } label: {
                        Image(systemName: "ellipsis.circle")
                    }
                    .menuStyle(.borderlessButton)
                    .fixedSize()
                    .accessibilityLabel(tr("Account options"))
                }
            }
        }
    }
}

private struct AccountDetails: View {
    @Bindable var model: SettingsModel
    let page: AccountPane
    @Binding var signature: String

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
                Text(page.signatureTitle).font(.headline)
                SignatureEditor(
                    text: $signature, label: fill(tr("Signature for {account}"), page.email), email: page.email)
                if let label = page.gmailImport {
                    HStack {
                        Spacer()
                        Button(label) {
                            Task {
                                if let text = await model.importGmailSignature(page.id) { signature = text }
                            }
                        }
                        .disabled(model.importingSignature.contains(page.id))
                    }
                }
                Text(page.signatureHelp).font(.callout).foregroundStyle(.secondary)
            }
            SendersSection(model: model, page: page)
            if let servers = page.servers {
                ServersSection(model: model, page: page, servers: servers)
            }
            ContactsSection(model: model, page: page)
            // Calendar for Invitations and Save New Contacts To.
            ForEach(Array(page.destinations.enumerated()), id: \.offset) { row, picker in
                DefaultPicker(picker: picker) { index in
                    Task { await model.setDestination(page.id, row: row, index) }
                }
            }
            if let space = model.spaces[page.id] {
                HStack {
                    Text(page.spaceTitle)
                    Spacer()
                    Text(space.line).foregroundStyle(.secondary)
                    if let end = space.end { Text(end).foregroundStyle(space.full ? .red : .secondary) }
                }
                if let fraction = space.fraction {
                    ProgressView(value: fraction).accessibilityHidden(true)
                }
            }
            if let subscribed = page.subscribed {
                Toggle(
                    isOn: Binding(
                        get: { subscribed.only },
                        set: { on in Task { await model.setOnlySubscribed(page.id, on) } })
                ) {
                    LabeledRow(title: subscribed.title, line: subscribed.line) { EmptyView() }
                }
                if let note = model.accountNotes[page.id] {
                    Text(note).foregroundStyle(.red)
                }
            }
            ForEach(Array(page.gmail.enumerated()), id: \.offset) { _, line in
                HStack {
                    if let title = line.title {
                        Text(title)
                        Spacer()
                        Text(line.text).foregroundStyle(.secondary)
                    } else {
                        Text(line.text).foregroundStyle(.secondary)
                        Spacer()
                    }
                    if let link = line.link, let url = URL(string: link.url) {
                        Link(link.label, destination: url)
                    }
                }
            }
            switch page.shared {
            case .owner(let title, let line):
                LabeledRow(title: title, line: line) { EmptyView() }
            case .offer(let teamsTitle, let teams):
                Toggle(
                    teamsTitle,
                    isOn: Binding(
                        get: { teams }, set: { on in Task { await model.setTeams(page.id, on) } }))
            case .nothing:
                EmptyView()
            }
            if let missing = page.missing {
                VStack(alignment: .leading, spacing: 2) {
                    Text(missing.title).font(.headline)
                    ForEach(missing.lines, id: \.self) { Text($0).foregroundStyle(.secondary) }
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(missing.name)
            }
        }
        .padding(.vertical, 6)
    }
}

private struct SendersSection: View {
    @Bindable var model: SettingsModel
    let page: AccountPane

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(page.sendersTitle).font(.headline)
                Spacer()
                if page.senders.editable {
                    Button(tr("Add Address")) { model.editSender(account: page.id, nil) }
                }
            }
            if let line = page.senders.gmailLine {
                HStack {
                    Text(line.text).foregroundStyle(.secondary)
                    if let url = URL(string: line.url) { Link(line.label, destination: url) }
                }
            }
            ForEach(page.senders.rows, id: \.sender.email) { row in
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(row.sender.email)
                        if !row.subtitle.isEmpty {
                            Text(row.subtitle).font(.callout).foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    if !row.own {
                        Button(tr("Signature…")) {
                            Task { await model.editSignature(account: page.id, email: row.sender.email) }
                        }
                        .accessibilityLabel(row.signatureName)
                    }
                    if page.senders.editable {
                        Button { model.editSender(account: page.id, row) } label: {
                            Image(systemName: "chevron.right")
                        }
                        .buttonStyle(.borderless)
                        .accessibilityLabel(fill(tr("Edit {template}"), row.sender.email))
                    }
                }
            }
        }
    }
}

private struct ServersSection: View {
    @Bindable var model: SettingsModel
    let page: AccountPane
    let servers: ServersData

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(servers.title).font(.headline)
            Text(servers.line).font(.callout).foregroundStyle(.secondary)
            ForEach(Array(servers.lines.enumerated()), id: \.offset) { _, line in
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(line.title)
                        Text(line.subtitle).font(.callout).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if let kind = line.ask {
                        Button(servers.useIt) { Task { await model.useServer(page.id, kind) } }
                            .accessibilityLabel(line.askName)
                    }
                }
            }
            if let note = model.serverNotes[page.id] {
                Text(note).foregroundStyle(.red)
            }
            HStack {
                Spacer()
                // Looks for the calendar, contacts and rules servers once more.
                Button(tr("Find Again")) { Task { await model.findServersAgain(page.id) } }
                    .disabled(model.findingServers.contains(page.id))
                if servers.canEdit {
                    Button(tr("Edit…")) { Task { await model.editServers(page.id) } }
                        .accessibilityLabel(fill(tr("Edit Servers for {account}"), page.email))
                }
            }
        }
    }
}

private struct ContactsSection: View {
    @Bindable var model: SettingsModel
    let page: AccountPane

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            switch page.contacts {
            case .shared(let line), .notOffered(let line):
                LabeledRow(title: page.contactsTitle, line: line) { EmptyView() }
            case .grant(let title, let line, let button):
                LabeledRow(title: title, line: line) {
                    Button(button) { Task { await model.grantAccess(page.id) } }
                        .accessibilityLabel(fill(tr("Grant Access for {account}"), page.email))
                }
            case .switch(let title, let on, let explain):
                Toggle(
                    isOn: Binding(
                        get: { on }, set: { value in Task { await model.setContacts(page.id, value) } })
                ) {
                    LabeledRow(title: title, line: explain) { EmptyView() }
                }
            }
            switch page.calendar {
            case .connect:
                LabeledRow(title: tr("Calendar"), line: tr("Not connected")) {
                    Button(tr("Connect")) { Task { await model.grantAccess(page.id) } }
                        .accessibilityLabel(fill(tr("Connect the calendar for {account}"), page.email))
                }
            case .grant(let line):
                LabeledRow(title: tr("Calendar"), line: line) {
                    Button(tr("Grant Access")) { Task { await model.grantAccess(page.id) } }
                }
            case .notOffered(let line):
                LabeledRow(title: tr("Calendar"), line: line) { EmptyView() }
            case .reads:
                EmptyView()
            }
        }
    }
}

func fill(_ text: String, _ value: String) -> String {
    // The placeholder is named in the msgid; Rust's `fill` is the one that
    // knows the names, so the single value goes to whichever one the text has.
    var out = text
    if let open = out.firstIndex(of: "{"), let close = out[open...].firstIndex(of: "}") {
        out.replaceSubrange(open...close, with: value)
    }
    return out
}
