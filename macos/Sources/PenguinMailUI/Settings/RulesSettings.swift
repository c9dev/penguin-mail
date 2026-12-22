import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Rules: a choice of account, then its rules in plain words, with the
/// form that adds or edits one.
struct RulesSettings: View {
    @Bindable var model: SettingsModel

    var body: some View {
        VStack(spacing: 0) {
            if model.rulesAccounts.count > 1 {
                Picker(
                    tr("Account"),
                    selection: Binding(
                        get: { model.rules?.account ?? model.rulesAccounts[0].id },
                        set: { id in Task { await model.openRules(id) } })
                ) {
                    ForEach(model.rulesAccounts, id: \.id) { Text($0.email).tag($0.id) }
                }
                .padding([.horizontal, .top])
            }
            if let rules = model.rules {
                RulesList(model: rules)
            } else {
                Spacer()
            }
        }
        .task { await model.load(.rules) }
    }
}

struct RulesList: View {
    @Bindable var model: RulesModel

    var body: some View {
        Group {
            switch model.phase {
            case .loading:
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            case .permission(let heading, let body):
                Notice(heading: heading, line: body) {
                    Button(tr("Grant Access")) { model.allow() }
                }
            case .problem(let heading, let line):
                Notice(heading: heading, line: line) { EmptyView() }
            case .list(let page):
                Form {
                    if let banner = page.banner {
                        Section {
                            Text(banner.line)
                            if let url = URL(string: banner.url) { Link(banner.label, destination: url) }
                        }
                    }
                    if let empty = page.empty {
                        Section {
                            Text(tr("No Rules")).font(.headline)
                            Text(empty).foregroundStyle(.secondary)
                            Button(page.newRule) { Task { await model.openForm() } }
                        }
                    } else {
                        if let runAll = page.runAll {
                            Section {
                                Button {
                                    Task { await model.beginRun(nil) }
                                } label: {
                                    Label(runAll, systemImage: "play")
                                }
                            }
                        }
                        Section {
                            if let waiting = page.waiting {
                                Label(waiting, systemImage: "wifi.slash").foregroundStyle(.orange)
                            }
                            ForEach(Array(page.rows.enumerated()), id: \.offset) { index, row in
                                RuleRow(model: model, row: row, index: index, runOne: page.runOne)
                            }
                            Button(tr("Add Rule")) { Task { await model.openForm() } }
                        } header: {
                            Text(page.title)
                        } footer: {
                            if let line = page.description { Text(line) }
                        }
                    }
                    if !page.elsewhere.isEmpty {
                        Section {
                            ForEach(page.elsewhere, id: \.self) { first in
                                Label(first, systemImage: "lock").lineLimit(1)
                            }
                        } header: {
                            Text(page.elsewhereTitle)
                        } footer: {
                            Text(page.elsewhereHelp)
                        }
                    }
                    if let ran = model.ran {
                        Section {
                            HStack {
                                Text(ran.line)
                                Spacer()
                                if ran.undo {
                                    Button(tr("Undo")) { Task { await model.undoRun() } }
                                }
                            }
                        }
                    }
                    if let note = model.note {
                        Section { Text(note).foregroundStyle(.secondary) }
                    }
                }
                .formStyle(.grouped)
            }
        }
        .task(id: model.account) { await model.loadOnce() }
        .sheet(item: $model.form) { draft in RuleSheet(model: model, draft: draft) }
        .sheet(item: $model.run) { state in RuleRunSheet(model: model, state: state) }
        .confirmationDialog(
            model.replace?.heading ?? "",
            isPresented: Binding(
                get: { model.replace != nil }, set: { if !$0 { model.keepScript() } }),
            titleVisibility: .visible
        ) {
            Button(tr("Replace"), role: .destructive) { Task { await model.replaceAndRetry() } }
            Button(tr("Cancel"), role: .cancel) { model.keepScript() }
        } message: {
            Text(model.replace?.body ?? "")
        }
    }
}

private struct RuleRow: View {
    let model: RulesModel
    let row: RuleRowData
    let index: Int
    let runOne: String

    var body: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.criteria)
                Text(row.action).font(.callout).foregroundStyle(.secondary)
                if let note = row.note { Text(note).font(.callout).foregroundStyle(.secondary) }
            }
            .opacity(row.off ? 0.6 : 1)
            Spacer()
            if row.readOnly {
                Image(systemName: "lock").foregroundStyle(.secondary)
            } else if let id = row.id {
                Button { Task { await model.openForm(editing: id) } } label: {
                    Image(systemName: "pencil")
                }
                .buttonStyle(.borderless)
                .accessibilityLabel(row.editName)
                .help(tr("Edit Rule"))
                Button { Task { await model.delete(id) } } label: {
                    Image(systemName: "trash")
                }
                .buttonStyle(.borderless)
                .accessibilityLabel(row.deleteName)
                .help(tr("Delete Rule"))
            }
            // A rule Rust cannot run says why, in place of the item.
            Menu {
                Button(runOne) { Task { await model.beginRun(index) } }
                    .disabled(row.runBlocked != nil)
                if let blocked = row.runBlocked {
                    Text(blocked)
                }
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .menuStyle(.borderlessButton)
            .fixedSize()
            .help(tr("More"))
            .accessibilityLabel(row.optionsName)
        }
    }
}

/// A heading and a line, with what to do about it.
struct Notice<Action: View>: View {
    let heading: String
    let line: String
    @ViewBuilder let action: Action

    var body: some View {
        VStack(spacing: 10) {
            Text(heading).font(.headline)
            Text(line).foregroundStyle(.secondary).multilineTextAlignment(.center)
            action
        }
        .padding(30)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// The rule form: when mail matches, and what to do with it.
struct RuleSheet: View {
    let model: RulesModel
    @Bindable var draft: RuleDraft

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(draft.words.title).font(.headline).padding([.horizontal, .top], 20)
            Form {
                if let source = draft.words.source {
                    Section(source.heading) { Text(source.detail).textSelection(.enabled) }
                }
                Section {
                    Picker(
                        tr("Match Sender"),
                        selection: Binding(
                            get: { Int(draft.senderMode) }, set: { draft.senderMode = UInt32($0) })
                    ) {
                        ForEach(Array(draft.words.senderModes.enumerated()), id: \.offset) { i, name in
                            Text(name).tag(i)
                        }
                    }
                    if draft.senderMode != 0 {
                        TextField(draft.senderMode == 2 ? tr("Sender Domain") : tr("From"), text: $draft.from)
                    }
                    if draft.senderMode == 2 {
                        Toggle(isOn: $draft.includeSubdomains) {
                            LabeledRow(
                                title: tr("Include Subdomains"),
                                line: tr("For example, example.com also matches lists.example.com.")
                            ) { EmptyView() }
                        }
                    }
                    if let source = draft.words.source {
                        Picker(source.recipientTitle, selection: $draft.recipient) {
                            Text(source.anyRecipient).tag(0)
                            ForEach(Array(source.recipients.enumerated()), id: \.offset) { i, address in
                                Text(address).tag(i + 1)
                            }
                        }
                    }
                    TextField(tr("To"), text: $draft.to)
                    if let source = draft.words.source {
                        Toggle(source.useSubjectTitle, isOn: $draft.useSubject)
                            .disabled(!source.subjectUsable)
                    }
                    TextField(tr("Subject Contains"), text: $draft.subject)
                    TextField(tr("Has the Words"), text: $draft.hasWords)
                    TextField(tr("Doesn't Have"), text: $draft.notWords)
                    Toggle(tr("Has an Attachment"), isOn: $draft.hasAttachment)
                        .disabled(draft.words.source.map { !$0.attachmentUsable } ?? false)
                } header: {
                    Text(tr("When Mail Matches"))
                } footer: {
                    Text(tr("All selected conditions must match."))
                }
                Section(tr("Do This")) {
                    Toggle(tr("Skip the Inbox"), isOn: $draft.skipInbox)
                    Toggle(tr("Mark as Read"), isOn: $draft.markRead)
                    Toggle(tr("Star It"), isOn: $draft.star)
                    Picker(
                        draft.words.labelTitle,
                        selection: Binding(
                            get: { draft.label ?? "" }, set: { draft.label = $0.isEmpty ? nil : $0 })
                    ) {
                        Text(draft.words.noLabel).tag("")
                        ForEach(draft.words.labels, id: \.id) { Text($0.name).tag($0.id) }
                    }
                    if draft.words.neverSpamOffered {
                        Toggle(tr("Never Send to Spam"), isOn: $draft.neverSpam)
                    }
                    Toggle(tr("Delete It"), isOn: $draft.trash)
                }
                if let note = draft.words.unshownNote {
                    Section { Text(note).foregroundStyle(.secondary) }
                }
                if let problem = draft.problem {
                    Section { Text(problem).foregroundStyle(.red) }
                }
            }
            .formStyle(.grouped)
            HStack {
                Button(tr("Cancel")) { model.form = nil }.keyboardShortcut(.cancelAction)
                Spacer()
                Button(draft.words.verb) { Task { await model.save() } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
            }
            .padding(20)
        }
        .frame(width: 520, height: 640)
    }
}

/// Automatic Reply: the switch, the days, the message and who gets it.
public struct AutoReplySheet: View {
    @Bindable var model: AutoReplyModel
    let dismiss: () -> Void

    public init(model: AutoReplyModel, dismiss: @escaping () -> Void) {
        self.model = model
        self.dismiss = dismiss
    }

    public var body: some View {
        VStack(spacing: 0) {
            Text(tr("Automatic Reply")).font(.headline).padding(20)
            switch model.phase {
            case .loading:
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            case .elsewhere(let line, let url, let label):
                Notice(heading: line, line: "") {
                    if let url = URL(string: url) { Link(label, destination: url) }
                }
            case .problem(let heading, let line):
                Notice(heading: heading, line: line) { EmptyView() }
            case .permission(let heading, let body):
                Notice(heading: heading, line: body) {
                    Button(tr("Grant Access")) {
                        dismiss()
                        model.allow()
                    }
                }
            case .form:
                if let fields = model.fields {
                    Form {
                        Section {
                            Toggle(isOn: $model.enabled) {
                                LabeledRow(title: tr("Send Automatic Replies"), line: fields.awayLine) {
                                    EmptyView()
                                }
                            }
                        }
                        Section(tr("Dates")) {
                            Toggle(tr("Only Between These Dates"), isOn: $model.dated)
                            DatePicker(tr("First Day"), selection: $model.first, displayedComponents: .date)
                                .disabled(!model.dated)
                            DatePicker(tr("Last Day"), selection: $model.last, displayedComponents: .date)
                                .disabled(!model.dated)
                        }
                        .disabled(!model.enabled)
                        Section {
                            if fields.showsSubject { TextField(tr("Subject"), text: $model.subject) }
                            TextEditor(text: $model.body)
                                .frame(minHeight: 140)
                                .accessibilityLabel(tr("Message"))
                                .overlay(alignment: .topLeading) {
                                    if model.body.isEmpty {
                                        Text(fields.placeholder).foregroundStyle(.secondary)
                                            .padding(.top, 8).padding(.leading, 5).allowsHitTesting(false)
                                    }
                                }
                        } header: {
                            Text(tr("Message"))
                        } footer: {
                            if let note = fields.messageNote { Text(note) }
                        }
                        .disabled(!model.enabled)
                        if fields.showsContactsOnly {
                            Section {
                                Toggle(tr("Only Reply to My Contacts"), isOn: $model.contactsOnly)
                            }
                            .disabled(!model.enabled)
                        }
                        if let failure = model.failure {
                            Section { Text(failure).foregroundStyle(.red) }
                        }
                    }
                    .formStyle(.grouped)
                }
            }
            HStack {
                Button(tr("Cancel")) { dismiss() }.keyboardShortcut(.cancelAction)
                Spacer()
                Button(tr("Save")) { Task { await model.save() } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(model.phase != .form || model.saving)
            }
            .padding(20)
        }
        .frame(width: 480, height: 640)
        .task { await model.load() }
    }
}

/// Run Rule Now and Run All Rules Now: the folder, what Rust found the
/// rules would change there, and Run.
struct RuleRunSheet: View {
    let model: RulesModel
    let state: RuleRun

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(state.title).font(.headline)
            Picker(
                tr("Folder"),
                selection: Binding(
                    get: { state.place },
                    set: { place in Task { await model.choose(place: place, in: state) } })
            ) {
                ForEach(Array(state.places.enumerated()), id: \.offset) { index, name in
                    Text(name).tag(index)
                }
            }
            .disabled(state.phase == .running)
            Text(state.heading).font(.subheadline).foregroundStyle(.secondary)
            Group {
                switch state.phase {
                case .checking:
                    HStack {
                        ProgressView().controlSize(.small)
                        Text(tr("Checking…"))
                    }
                case .plan(let rows, let notes, _):
                    List {
                        ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                            HStack {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(row.criteria)
                                    Text(row.action).font(.callout).foregroundStyle(.secondary)
                                }
                                Spacer()
                                Text(row.count).monospacedDigit().foregroundStyle(.secondary)
                            }
                        }
                        ForEach(notes, id: \.self) { Text($0).foregroundStyle(.secondary) }
                    }
                    .frame(minHeight: 160)
                case .running:
                    ProgressView(value: state.fraction)
                        .accessibilityLabel(state.title)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack {
                Spacer()
                Button(tr("Cancel")) { Task { await model.cancelRun() } }
                    .keyboardShortcut(.cancelAction)
                Button(tr("Run")) { Task { await model.runNow(state) } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!state.canRun)
            }
        }
        .padding(20)
        .frame(width: 460)
    }
}
