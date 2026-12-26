import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The composer window's content, laid out as Mail's: the header rows
/// with their labels on the left and hairlines between them, then the
/// body filling the rest. Send, the files and the formatting live in the
/// window's toolbar, which the host bridges from `.toolbar`.
public struct ComposeView: View {
    /// The smallest a composer's window gets.
    public static let least = CGSize(width: 480, height: 380)

    @Bindable var model: ComposeModel
    @Environment(\.colorScheme) private var colorScheme
    @State private var address = ""
    @State private var linkWords = ""
    @State private var dropping = false

    public init(model: ComposeModel) {
        self.model = model
    }

    // In three parts: as one expression, the Swift compiler gives up on it on
    // a slow machine.
    public var body: some View {
        asking
            .sheet(isPresented: $model.choosingTime) { SendLaterSheet(model: model) }
            .background {
                // Mail sends on Command-Shift-D, which the toolbar's Send
                // carries; Command-Return, which this composer always took,
                // stays as a second way in.
                Button(tr("Send"), action: send)
                    .keyboardShortcut(.return, modifiers: .command)
                    .disabled(model.phase != .editing || model.sendQueued)
                    .opacity(0)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
            .overlay {
                if dropping {
                    RoundedRectangle(cornerRadius: 8).strokeBorder(.tint, lineWidth: 3).padding(4)
                        .allowsHitTesting(false)
                }
            }
            .dropDestination(for: URL.self) { urls, _ in
                let files = urls.filter(\.isFileURL)
                guard model.takesEdits, !files.isEmpty else { return false }
                Task { await model.attach(files, inline: true) }
                return true
            } isTargeted: {
                dropping = $0
            }
            .task { await model.start() }
            .onChange(of: model.problems) { _, now in Spoken.say(now.joined(separator: "\n")) }
            // From the start: a message that came back says why as it opens.
            .onChange(of: model.notice, initial: true) { _, now in Spoken.say(now) }
            .sheet(isPresented: $model.savingTemplate) { ComposeTemplateSheet(model: model) }
            .sheet(item: $model.describing) { asked in DescribePictureSheet(model: model, asked: asked) }
            .sheet(item: $model.writingReview) { review in WritingSheet(model: model, review: review) }
            .frame(minWidth: Self.least.width, minHeight: Self.least.height)
    }

    /// The message in its window, and the questions it asks.
    private var asking: some View {
        message
            .background(.background)
            .focusedSceneValue(\.composeModel, model)
            .navigationTitle(model.title)
            .navigationSubtitle(model.scheduledLine ?? "")
            .toolbar { toolbar }
            .alert(
                model.question?.title ?? "",
                isPresented: Binding(get: { model.question != nil }, set: { _ in }),
                presenting: model.question
            ) { asked in
                Button(asked.safe, role: asked.kind == .readable ? .cancel : nil) {
                    Task { await model.stayAndFix() }
                }
                Button(asked.go, role: asked.kind == .readable ? .destructive : nil) {
                    Task { await model.goAnyway() }
                }
            } message: { asked in
                Text(asked.detail)
            }
            .background {
                Color.clear.alert(
                    model.closeAsked?.title ?? "",
                    isPresented: Binding(get: { model.closeAsked != nil }, set: { _ in }),
                    presenting: model.closeAsked
                ) { asked in
                    Button(asked.save) { Task { await model.answerClose(.save) } }
                        .keyboardShortcut(.defaultAction)
                    Button(asked.discard, role: .destructive) { Task { await model.answerClose(.discard) } }
                    Button(asked.cancel, role: .cancel) { Task { await model.answerClose(.cancel) } }
                } message: { asked in
                    Text(asked.detail)
                }
            }
    }

    private var message: some View {
        VStack(spacing: 0) {
            if let locked = model.locked {
                LockedBanner(model: model, locked: locked)
                Divider()
            }
            fields
                .disabled(!model.takesEdits)
                .zIndex(1)
            Divider()
            if model.markdownBarShown {
                MarkdownBar(model: model)
                Divider()
            }
            ZStack {
                BodyEditor(
                    body: model.body, takesFocus: !model.to.chips.isEmpty,
                    editable: model.bodyTakesEdits)
                    .opacity(model.previewing ? 0 : 1)
                    .allowsHitTesting(!model.previewing)
                    .accessibilityHidden(model.previewing)
                if model.previewing {
                    PreviewPane(page: model.previewPage)
                        .background(.background)
                }
            }
            if model.forwards || model.forwardRemoved != nil {
                Divider()
                ForwardedOriginal(model: model)
            }
            if !model.attachments.isEmpty || !model.reading.isEmpty {
                Divider()
                files
            }
            if !model.problems.isEmpty || model.notice != nil || model.closeFailed
                || model.pastedAsRich != nil
            {
                Divider()
                notices
            }
        }
    }

    private func send() {
        Task { await model.send() }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItem(placement: .navigation) {
            WritingMenuButton(model: model)
        }
        ToolbarItem(placement: .navigation) {
            Menu {
                ForEach(model.laterChoices, id: \.at) { choice in
                    Button(choice.label) {
                        Task { await model.send(when: .at(millis: choice.at)) }
                    }
                }
                Divider()
                Button(tr("Choose a Time…")) { model.choosingTime = true }
            } label: {
                Label(tr("Send"), systemImage: "paperplane")
            } primaryAction: {
                send()
            }
            .keyboardShortcut("d", modifiers: [.command, .shift])
            .disabled(model.phase != .editing || model.locked != nil || model.sendQueued)
            .help(tr("Send"))
            .accessibilityLabel(tr("Send"))
        }
        ToolbarItemGroup(placement: .primaryAction) {
            Button {
                Task { await model.attachFromPanel() }
            } label: {
                Label(tr("Attach Files…"), systemImage: "paperclip")
            }
            .disabled(!model.takesEdits)
            .help(tr("Attach Files…"))
            .accessibilityLabel(tr("Attach Files…"))
            Button {
                Task { await model.insertPicturesFromPanel() }
            } label: {
                Label(tr("Insert Image"), systemImage: "photo")
            }
            .disabled(!model.takesEdits)
            .help(tr("Insert Image"))
            .accessibilityLabel(tr("Insert Image"))
            Menu {
                Toggle(tr("Bcc Address Field"), isOn: $model.showsBcc)
                    .disabled(!model.bccCanHide && model.showsBcc)
            } label: {
                Label(tr("Header Fields"), systemImage: "line.3.horizontal")
            }
            .help(tr("Header Fields"))
            .accessibilityLabel(tr("Header Fields"))
            TemplateMenu(model: model)
            SecurityMenu(model: model)
        }
        ToolbarItemGroup(placement: .primaryAction) {
            styleButton(.bold, title: tr("Bold"), symbol: "bold")
            styleButton(.italic, title: tr("Italic"), symbol: "italic")
            Button {
                address = model.selectedLink?.absoluteString ?? ""
                model.linkRequested = true
            } label: {
                Label(tr("Add Link"), systemImage: "link")
            }
            .disabled(!model.bodyTakesEdits)
            .help(tr("Add Link"))
            .accessibilityLabel(tr("Add Link"))
            .popover(isPresented: $model.linkRequested) { linkForm }
            Toggle(
                isOn: Binding(
                    get: { model.previewing },
                    set: { model.setPreviewing($0, dark: colorScheme == .dark) })
            ) {
                Label(tr("Preview"), systemImage: "eye")
            }
            .help(tr("Preview"))
            .accessibilityLabel(tr("Preview"))
            Menu {
                FormatItems(model: model)
            } label: {
                Label(tr("Format"), systemImage: "textformat")
            }
            .help(tr("Format"))
            .accessibilityLabel(tr("Format"))
        }
        ToolbarItemGroup(placement: .primaryAction) {
            Button {
                model.toggle(list: .bullets)
            } label: {
                Label(tr("Bulleted List"), systemImage: "list.bullet")
            }
            .disabled(!model.bodyTakesEdits)
            .help(tr("Bulleted List"))
            .accessibilityLabel(tr("Bulleted List"))
            Button {
                model.toggle(list: .numbers)
            } label: {
                Label(tr("Numbered List"), systemImage: "list.number")
            }
            .disabled(!model.bodyTakesEdits)
            .help(tr("Numbered List"))
            .accessibilityLabel(tr("Numbered List"))
        }
    }

    /// The header rows in Mail's order: To, Cc, Bcc when asked for,
    /// Subject, and From last, only when there is a choice to make.
    private var fields: some View {
        VStack(spacing: 0) {
            row(tr("To:")) { RecipientRow(field: model.to, model: model, title: tr("To")) }
            .zIndex(model.to.suggestions.isEmpty ? 0 : 2)
            if let line = model.redirectLine {
                Text(line)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.leading, 72)
                    .padding(.trailing, 14)
                    .padding(.bottom, 6)
            }
            hairline
            row(tr("Cc:")) { RecipientRow(field: model.cc, model: model, title: tr("Cc")) }
            .zIndex(model.cc.suggestions.isEmpty ? 0 : 2)
            if model.showsBcc {
                hairline
                row(tr("Bcc:")) { RecipientRow(field: model.bcc, model: model, title: tr("Bcc")) }
            .zIndex(model.bcc.suggestions.isEmpty ? 0 : 2)
            }
            hairline
            row(tr("Subject:")) { field(tr("Subject"), text: $model.subject) }
            if model.identities.count > 1 || model.fromRow?.suffixes == true
                || model.fromRow?.masks == true
            {
                hairline
                row(tr("From:")) {
                    if model.identities.count > 1 {
                    Menu {
                        Picker(tr("From"), selection: fromChoice) {
                            ForEach(model.identities, id: \.self) { identity in
                                Text(identity.label).tag(identity)
                            }
                        }
                        .pickerStyle(.inline)
                        .labelsHidden()
                    } label: {
                        Text(fromChoice.wrappedValue.label)
                    }
                    .menuStyle(.borderlessButton)
                    .fixedSize()
                    .accessibilityLabel(tr("From"))
                    } else if let row = model.fromRow {
                        Text(row.base)
                    }
                    SenderExtras(model: model)
                    Spacer(minLength: 0)
                }
            }
        }
    }

    /// A field with no box and no placeholder: the label beside it says
    /// what goes in, and VoiceOver reads `title`.
    private func field(_ title: String, text: Binding<String>) -> some View {
        TextField(title, text: text, prompt: Text(verbatim: ""))
            .textFieldStyle(.plain)
            .labelsHidden()
            .accessibilityLabel(title)
    }

    private var hairline: some View {
        Divider().padding(.leading, 14)
    }

    private func row<Content: View>(_ label: String, @ViewBuilder _ content: () -> Content) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(label)
                .foregroundStyle(.secondary)
                .frame(minWidth: 58, alignment: .trailing)
                .accessibilityHidden(true)
            content()
        }
        .padding(.leading, 8)
        .padding(.trailing, 14)
        .frame(minHeight: 30)
    }

    /// The identity the model sends from, found among those it may.
    private var fromChoice: Binding<Identity> {
        Binding(
            get: {
                model.currentIdentity ?? model.identities[0]
            },
            set: { identity in Task { await model.changeFrom(identity) } })
    }

    private func styleButton(_ style: TextStyle, title: String, symbol: String) -> some View {
        Button {
            model.toggle(style)
        } label: {
            Label(title, systemImage: symbol)
        }
        .disabled(!model.bodyTakesEdits)
        .help(title)
        .accessibilityLabel(title)
        .accessibilityAddTraits(model.isActive(style) ? .isSelected : [])
        .foregroundStyle(model.isActive(style) ? Color.accentColor : Color.primary)
    }

    private var linkForm: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextField(tr("Text"), text: $linkWords)
                .frame(width: 260)
            TextField(tr("URL"), text: $address)
                .frame(width: 260)
                .onSubmit(applyLink)
            HStack {
                if model.selectedLink != nil {
                    Button(tr("Remove Link")) {
                        model.setLink(nil)
                        model.linkRequested = false
                    }
                }
                Spacer()
                Button(tr("Cancel")) { model.linkRequested = false }
                    .keyboardShortcut(.cancelAction)
                Button(tr("Add"), action: applyLink)
                    .keyboardShortcut(.defaultAction)
                    .disabled(newBodyLink(words: linkWords, address: address) == nil)
            }
        }
        .padding(12)
        .onAppear {
            linkWords = model.selectedWords
            address = model.selectedLink?.absoluteString ?? ""
        }
    }

    private func applyLink() {
        guard model.addLink(words: linkWords, address: address) else { return }
        model.linkRequested = false
    }

    private var files: some View {
        VStack(alignment: .leading, spacing: 0) {
            // Pictures in the body are counted with the body, as in the
            // Linux app.
            if let line = filesLine(
                sizes: model.attachments.filter { $0.contentId == nil }.map { UInt64($0.data.count) })
            {
                Text(line)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 12)
                    .padding(.top, 6)
            }
            fileChips
        }
    }

    private var fileChips: some View {
        ScrollView(.horizontal) {
            HStack {
                ForEach(Array(model.attachments.enumerated()), id: \.offset) { index, file in
                    HStack(spacing: 4) {
                        // The file's name opens it in Quick Look, as a
                        // file in a received message does.
                        Button {
                            Task { await model.previewAttachment(at: index) }
                        } label: {
                            HStack(spacing: 4) {
                                Image(systemName: "doc")
                                Text(file.filename).lineLimit(1)
                                Text(fileSize(bytes: UInt64(file.data.count)))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .buttonStyle(.plain)
                        .help(fill(tr("{file}, preview"), ["file": file.filename]))
                        .accessibilityLabel(fill(tr("{file}, preview"), ["file": file.filename]))
                        Button {
                            model.removeAttachment(at: index)
                        } label: {
                            Label(fill(tr("Remove {file}"), ["file": file.filename]), systemImage: "xmark.circle.fill")
                        }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .disabled(!model.takesEdits)
                        .accessibilityLabel(fill(tr("Remove {file}"), ["file": file.filename]))
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(.quaternary, in: Capsule())
                }
                ForEach(model.reading) { file in
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.small)
                        Text(file.name).lineLimit(1).foregroundStyle(.secondary)
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(.quaternary, in: Capsule())
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(fill(tr("Reading {file}"), ["file": file.name]))
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
        }
    }

    private var notices: some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(model.problems, id: \.self) { problem in
                    Text(problem).foregroundStyle(.red)
                }
                if let notice = model.notice {
                    Text(notice).foregroundStyle(.secondary)
                }
                if let kept = model.keptLine, model.notice != nil {
                    Text(kept).font(.caption).foregroundStyle(.tertiary)
                }
            }
            .accessibilityElement(children: .combine)
            Spacer()
            if model.pastedAsRich != nil {
                Button(tr("Paste as Plain Text")) { model.pasteAsPlainText() }
            }
            if model.closeFailed {
                Button(tr("Discard"), role: .destructive) { Task { await model.discard() } }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 6)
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
            } else if let offer = model.offering {
                VStack(alignment: .leading, spacing: 2) {
                    if let notice = model.notice { Text(notice).fontWeight(.medium) }
                    Text(offer.title)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Button(tr("Save")) { Task { await model.saveOffer() } }
                Button {
                    model.closeOffer()
                } label: {
                    Label(tr("Close"), systemImage: "xmark")
                        .labelStyle(.iconOnly)
                }
                .buttonStyle(.borderless)
                .accessibilityLabel(tr("Close"))
            } else if let notice = model.notice {
                Text(notice)
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .glassEffect()
        .onHover { model.hovering = $0 }
        .accessibilityElement(children: .contain)
    }
}

/// What follows the From menu: the field for a suffix, the button that makes
/// a masked address, and the address the message really goes out from once
/// that is not the one in the menu.
struct SenderExtras: View {
    @Bindable var model: ComposeModel
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 8) {
            if let row = model.fromRow {
                if row.suffixes && !row.masked {
                    TextField(tr("Address Suffix"), text: $model.typedSuffix, prompt: Text(tr("+suffix or .suffix")))
                        .textFieldStyle(.roundedBorder)
                        .frame(width: 130)
                        .focused($focused)
                        .onSubmit { Task { await model.commitSuffix() } }
                        .onChange(of: focused) { _, now in
                            if !now { Task { await model.commitSuffix() } }
                        }
                }
                if row.masks {
                    Button {
                        Task { await model.makeMaskedAddress() }
                    } label: {
                        Label(tr("New Masked Address"), systemImage: "theatermasks")
                            .labelStyle(.iconOnly)
                    }
                    .buttonStyle(.borderless)
                    .help(tr("New Masked Address"))
                }
                if !row.suffix.isEmpty || row.masked {
                    Text(row.shown)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                if row.masked {
                    Text(tr("Masked"))
                        .font(.caption)
                        .padding(.horizontal, 6)
                        .background(.quaternary, in: Capsule())
                }
            }
        }
    }
}

/// The forwarded original under the editor: a row that shows it as it will
/// go out or takes it out of the message, and after that the line that
/// offers it back.
struct ForwardedOriginal: View {
    let model: ComposeModel
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                if let removed = model.forwardRemoved {
                    Text(removed).foregroundStyle(.secondary)
                    Button(tr("Undo")) { Task { await model.restoreForward() } }
                } else {
                    Button {
                        Task { await model.toggleForward(dark: colorScheme == .dark) }
                    } label: {
                        Label(tr("Forwarded Message"), systemImage: model.forwardShown ? "chevron.down" : "chevron.right")
                    }
                    .buttonStyle(.borderless)
                    Spacer()
                    Button {
                        Task { await model.dropForward() }
                    } label: {
                        Label(tr("Do Not Forward the Original"), systemImage: "xmark")
                            .labelStyle(.iconOnly)
                    }
                    .buttonStyle(.borderless)
                    .help(tr("Do Not Forward the Original"))
                    .accessibilityLabel(tr("Do Not Forward the Original"))
                    .disabled(model.locked != nil)
                }
                if model.forwardRemoved != nil { Spacer() }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 6)
            if model.forwardShown {
                PreviewPane(page: model.forwardPage)
                    .frame(height: 240)
            }
        }
    }
}
