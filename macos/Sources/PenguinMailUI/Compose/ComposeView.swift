import PenguinMailFFI
import SwiftUI

/// The composer window's content: the address rows, a formatting bar, the
/// body, the files, and Send.
public struct ComposeView: View {
    @Bindable var model: ComposeModel
    @State private var linking = false
    @State private var address = ""
    @State private var dropping = false

    public init(model: ComposeModel) {
        self.model = model
    }

    public var body: some View {
        VStack(spacing: 0) {
            fields
            Divider()
            formatBar
            TextEditor(text: $model.body, selection: $model.selection)
                .font(.body)
                .scrollContentBackground(.hidden)
                .padding(.horizontal, 8)
                .accessibilityLabel(tr("Message"))
            if !model.attachments.isEmpty {
                Divider()
                files
            }
            if !model.problems.isEmpty || model.notice != nil {
                Divider()
                notices
            }
            Divider()
            sendBar
        }
        .navigationTitle(model.title)
        .overlay {
            if dropping {
                RoundedRectangle(cornerRadius: 8).strokeBorder(.tint, lineWidth: 3).padding(4)
                    .allowsHitTesting(false)
            }
        }
        .dropDestination(for: URL.self) { urls, _ in
            let files = urls.filter(\.isFileURL)
            guard !files.isEmpty else { return false }
            Task { await model.attach(files) }
            return true
        } isTargeted: {
            dropping = $0
        }
        .task { await model.start() }
        .frame(minWidth: 480, minHeight: 380)
    }

    private var fields: some View {
        VStack(spacing: 0) {
            if model.identities.count > 1 {
                row(tr("From")) {
                    Picker(tr("From"), selection: fromChoice) {
                        ForEach(model.identities, id: \.self) { identity in
                            Text(identity.label).tag(identity)
                        }
                    }
                    .labelsHidden()
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                Divider()
            }
            row(tr("To")) {
                TextField(tr("To"), text: $model.to)
                    .textFieldStyle(.plain)
                Button {
                    model.showsCopies.toggle()
                } label: {
                    Label(
                        model.showsCopies ? tr("Hide Cc and Bcc") : tr("Show Cc and Bcc"),
                        systemImage: model.showsCopies ? "chevron.up" : "chevron.down")
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
                .help(model.showsCopies ? tr("Hide Cc and Bcc") : tr("Show Cc and Bcc"))
                .accessibilityLabel(model.showsCopies ? tr("Hide Cc and Bcc") : tr("Show Cc and Bcc"))
            }
            if model.showsCopies {
                Divider()
                row(tr("Cc")) { TextField(tr("Cc"), text: $model.cc).textFieldStyle(.plain) }
                Divider()
                row(tr("Bcc")) { TextField(tr("Bcc"), text: $model.bcc).textFieldStyle(.plain) }
            }
            Divider()
            row(tr("Subject")) {
                TextField(tr("Subject"), text: $model.subject).textFieldStyle(.plain)
            }
        }
    }

    private func row<Content: View>(_ label: String, @ViewBuilder _ content: () -> Content) -> some View {
        HStack(spacing: 8) {
            Text(label)
                .foregroundStyle(.secondary)
                .frame(width: 64, alignment: .trailing)
                .accessibilityHidden(true)
            content()
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
    }

    /// The identity the model sends from, found among those it may.
    private var fromChoice: Binding<Identity> {
        Binding(
            get: {
                model.identities.first { $0.account == model.account && $0.email == model.from }
                    ?? model.identities[0]
            },
            set: { identity in Task { await model.changeFrom(identity) } })
    }

    private var formatBar: some View {
        HStack(spacing: 4) {
            styleButton(.bold, title: tr("Bold"), symbol: "bold")
            styleButton(.italic, title: tr("Italic"), symbol: "italic")
            Divider().frame(height: 16)
            Button {
                address = model.selectedLink?.absoluteString ?? ""
                linking = true
            } label: {
                Label(tr("Add Link"), systemImage: "link")
            }
            .labelStyle(.iconOnly)
            .help(tr("Add Link"))
            .accessibilityLabel(tr("Add Link"))
            .keyboardShortcut("k", modifiers: .command)
            .popover(isPresented: $linking) { linkForm }
            Button {
                model.toggle(list: .bullets)
            } label: {
                Label(tr("Bulleted List"), systemImage: "list.bullet")
            }
            .labelStyle(.iconOnly)
            .help(tr("Bulleted List"))
            .accessibilityLabel(tr("Bulleted List"))
            Button {
                model.toggle(list: .numbers)
            } label: {
                Label(tr("Numbered List"), systemImage: "list.number")
            }
            .labelStyle(.iconOnly)
            .help(tr("Numbered List"))
            .accessibilityLabel(tr("Numbered List"))
            Spacer()
            Button {
                Task { await model.attachFromPanel() }
            } label: {
                Label(tr("Attach Files…"), systemImage: "paperclip")
            }
            .labelStyle(.iconOnly)
            .help(tr("Attach Files…"))
            .accessibilityLabel(tr("Attach Files…"))
        }
        .buttonStyle(.borderless)
        .padding(.horizontal, 10)
        .padding(.vertical, 4)
    }

    private func styleButton(_ style: TextStyle, title: String, symbol: String) -> some View {
        Button {
            model.toggle(style)
        } label: {
            Label(title, systemImage: symbol)
        }
        .labelStyle(.iconOnly)
        .help(title)
        .accessibilityLabel(title)
        .accessibilityAddTraits(model.isActive(style) ? .isSelected : [])
        .foregroundStyle(model.isActive(style) ? Color.accentColor : Color.primary)
    }

    private var linkForm: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextField(tr("URL"), text: $address)
                .frame(width: 260)
                .onSubmit(applyLink)
            HStack {
                if model.selectedLink != nil {
                    Button(tr("Remove Link")) {
                        model.setLink(nil)
                        linking = false
                    }
                }
                Spacer()
                Button(tr("Cancel")) { linking = false }
                    .keyboardShortcut(.cancelAction)
                Button(tr("Add"), action: applyLink)
                    .keyboardShortcut(.defaultAction)
                    .disabled(URL(string: address.trimmingCharacters(in: .whitespaces))?.scheme == nil)
            }
        }
        .padding(12)
    }

    private func applyLink() {
        guard let url = URL(string: address.trimmingCharacters(in: .whitespaces)), url.scheme != nil else {
            return
        }
        model.setLink(url)
        linking = false
    }

    private var files: some View {
        ScrollView(.horizontal) {
            HStack {
                ForEach(Array(model.attachments.enumerated()), id: \.offset) { index, file in
                    HStack(spacing: 4) {
                        Image(systemName: "doc")
                        Text(file.filename).lineLimit(1)
                        Button {
                            model.removeAttachment(at: index)
                        } label: {
                            Label(fill(tr("Remove {file}"), ["file": file.filename]), systemImage: "xmark.circle.fill")
                        }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .accessibilityLabel(fill(tr("Remove {file}"), ["file": file.filename]))
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(.quaternary, in: Capsule())
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
        }
    }

    private var notices: some View {
        VStack(alignment: .leading, spacing: 2) {
            ForEach(model.problems, id: \.self) { problem in
                Text(problem).foregroundStyle(.red)
            }
            if let notice = model.notice {
                Text(notice).foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }

    private var sendBar: some View {
        HStack {
            if model.closeFailed {
                Button(tr("Discard"), role: .destructive) { Task { await model.discard() } }
            }
            Spacer()
            Button(tr("Send")) { Task { await model.send() } }
                .keyboardShortcut(.return, modifiers: .command)
                .buttonStyle(.borderedProminent)
                .disabled(model.phase != .editing)
        }
        .padding(10)
    }
}

extension Identity {
    /// What the From menu says of an address.
    fileprivate var label: String {
        guard let name, !name.isEmpty else { return email }
        return "\(name) <\(email)>"
    }
}

/// The Undo Send offer and the line that follows a send, for the small
/// panel the host keeps at the foot of the screen.
public struct SendingBanner: View {
    let model: SendingModel

    public init(model: SendingModel) {
        self.model = model
    }

    public var body: some View {
        HStack(spacing: 12) {
            if model.waiting != nil {
                Text(tr("Sending…"))
                Button(tr("Undo")) { Task { await model.undo() } }
            } else if let notice = model.notice {
                Text(notice)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .glassEffect()
        .accessibilityElement(children: .contain)
    }
}
