import PenguinMailFFI
import PenguinMailModel
import SwiftUI
import UniformTypeIdentifiers

/// The conversations a drag carries, from the list to a sidebar row. Only
/// this app reads them.
struct DraggedThreads: Codable, Transferable {
    struct Key: Codable {
        let account: Int64
        let threadId: String
        let messageId: String?
    }

    let keys: [Key]

    init(_ threads: [ThreadKey]) {
        keys = threads.map { Key(account: $0.account, threadId: $0.threadId, messageId: $0.messageId) }
    }

    var threads: [ThreadKey] {
        keys.map { ThreadKey(account: $0.account, threadId: $0.threadId, messageId: $0.messageId) }
    }

    static var transferRepresentation: some TransferRepresentation {
        CodableRepresentation(contentType: .json)
    }
}

/// The toolbar button that opens the picker, and the picker itself in a
/// popover under it. A row's menu and the Move to command open the same one.
struct FilingButton: View {
    let model: MainModel

    var body: some View {
        Button {
            Task { await model.beginFiling() }
        } label: {
            Label(title, systemImage: "tag")
        }
        .disabled(!model.hasTarget)
        .help(title)
        .accessibilityLabel(title)
        .popover(
            isPresented: Binding(
                get: { model.filing != nil && !model.filingTags }, set: { if !$0 { model.endFiling() } }),
            arrowEdge: .bottom
        ) {
            if let picker = model.filing {
                LabelPicker(picker: picker)
            }
        }
    }

    private var title: String {
        model.commands.title(.label, or: tr("Labels"))
    }
}

/// The Tags button over the open conversation, shown for mail of an
/// account with tags, an Outlook account's colored categories, and its
/// picker in a popover under it. A message's menu opens the same one.
struct TagsButton: View {
    let model: MainModel

    var body: some View {
        Button {
            Task { await model.beginFiling(tags: true) }
        } label: {
            Label(title, systemImage: "tag.circle")
        }
        .disabled(!model.commands.isOn(.tag))
        .help(title)
        .accessibilityLabel(title)
        .popover(
            isPresented: Binding(
                get: { model.filing != nil && model.filingTags }, set: { if !$0 { model.endFiling() } }),
            arrowEdge: .bottom
        ) {
            if let picker = model.filing {
                LabelPicker(picker: picker)
            }
        }
    }

    private var title: String {
        model.commands.title(.tag, or: tr("Tags"))
    }
}

/// The rows Rust lists for the mail, a search field and, where Rust
/// allows it, the way to make one more.
struct LabelPicker: View {
    let picker: LabelPickerModel
    @State private var text = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let data = picker.data {
                Text(data.title).font(.headline)
                if let message = data.message {
                    Text(message).foregroundStyle(.secondary).frame(maxWidth: 240, alignment: .leading)
                } else if !data.placeholder.isEmpty {
                    // Rust leaves the placeholder empty where there is
                    // nothing to search, as in the Tags picker.
                    TextField(data.placeholder, text: $text)
                        .textFieldStyle(.roundedBorder)
                        .accessibilityLabel(data.placeholder)
                        .onChange(of: text) { _, typed in Task { await picker.search(typed) } }
                }
                if let inbox = data.moveToInbox {
                    Button(tr("Move to Inbox")) { Task { await picker.moveToInbox() } }
                        .disabled(!inbox)
                }
                if !picker.rows.isEmpty {
                    List(picker.rows, id: \.id) { row in
                        Button {
                            Task { await picker.pick(row) }
                        } label: {
                            HStack {
                                Image(systemName: Self.symbol(row.mark))
                                    .opacity(row.mark == .off ? 0 : 1)
                                    .frame(width: 16)
                                if let color = row.color {
                                    Circle().fill(Color(hex: color)).frame(width: 10, height: 10)
                                }
                                Text(row.name)
                                Spacer()
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(!row.enabled)
                        .accessibilityLabel(row.spoken)
                    }
                    .listStyle(.plain)
                    .frame(minHeight: 120, maxHeight: 260)
                } else if !text.isEmpty {
                    Text(data.noMatch).foregroundStyle(.secondary)
                }
                if let item = data.newItem {
                    Divider()
                    Button(creating(item)) { Task { await picker.createAndApply() } }
                        .disabled(text.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            } else {
                ProgressView().controlSize(.small)
            }
        }
        .padding(12)
        .frame(width: 260)
        .alert(
            picker.asking?.heading ?? "",
            isPresented: Binding(get: { picker.asking != nil }, set: { _ in }),
            presenting: picker.asking
        ) { ask in
            Button(ask.create) { Task { await picker.answer(create: true) } }
            if let only = ask.onlyExisting {
                Button(only) { Task { await picker.answer(create: false) } }
            }
            Button(tr("Cancel"), role: .cancel) { Task { await picker.answer(create: nil) } }
        } message: { ask in
            Text(ask.body)
        }
    }

    /// The button that makes the label typed, named for it once something
    /// is typed.
    private func creating(_ item: String) -> String {
        let name = text.trimmingCharacters(in: .whitespaces)
        return name.isEmpty ? item : fill(tr("Create “{name}”"), ["name": name])
    }

    static func symbol(_ mark: PickMarkKind) -> String {
        switch mark {
        case .on: "checkmark"
        case .mixed: "minus"
        case .off: "checkmark"
        }
    }
}
