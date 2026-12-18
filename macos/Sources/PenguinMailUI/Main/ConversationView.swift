import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The conversation shown, with what sits around it: the question about
/// remote pictures and the files. The main window's reading pane and a
/// message window both show one.
struct ConversationView: View {
    let conversation: Conversation
    /// What runs a message menu's items, or nil where there is none.
    var host: MessageMenuHost?
    /// What a queued card's button does, or nil where none acts.
    var queuedPress: ((QueuedButtonKind) -> Void)?
    /// A `mailto:` link in a message, for the window to answer.
    let mailto: @MainActor (String) -> Void
    @Environment(\.openURL) private var openURL

    var body: some View {
        Group {
            if conversation.key == nil {
                ContentUnavailableView(tr("No Conversation Selected"), systemImage: "envelope")
            } else {
                VStack(spacing: 0) {
                    if conversation.imageOffer != nil {
                        HStack {
                            Text(tr("Remote images are hidden to protect your privacy"))
                            Spacer()
                            Button(tr("Load Images")) { Task { await conversation.loadImages() } }
                        }
                        .padding(8)
                        .background(.bar)
                    }
                    if let offer = conversation.remember {
                        HStack {
                            Text(offer.line)
                            Spacer()
                            Button(tr("Always")) {
                                Task { await conversation.alwaysLoadImages(sender: offer.sender, domain: false) }
                            }
                            if let title = offer.fromDomain {
                                Button(title) {
                                    Task { await conversation.alwaysLoadImages(sender: offer.sender, domain: true) }
                                }
                            }
                            Button {
                                conversation.dismissRemember()
                            } label: {
                                Image(systemName: "xmark")
                            }
                            .buttonStyle(.borderless)
                            .accessibilityLabel(tr("Cancel"))
                        }
                        .padding(8)
                        .background(.bar)
                    }
                    if let card = conversation.queued, let queuedPress {
                        QueuedCard(card: card, press: queuedPress)
                    }
                    WebPage(
                        page: conversation.page,
                        patch: conversation.patch,
                        picture: { try await conversation.inlinePicture(at: $0) },
                        openLink: { url in Task { openURL(await conversation.linkToOpen(url)) } },
                        mailto: { mailto($0.absoluteString) },
                        toggle: { conversation.toggle(message: $0) },
                        saveAttachment: { id in
                            if let item = conversation.attachments.first(where: { $0.id == id }) {
                                Task { await conversation.save(item) }
                            }
                        },
                        previewAttachment: { id in
                            if let item = conversation.attachments.first(where: { $0.id == id }) {
                                Task { await conversation.preview(item) }
                            }
                        },
                        saveAllAttachments: { id in Task { await conversation.saveAll(message: id) } },
                        viewSource: { id in Task { await conversation.viewSource(message: id) } },
                        zoom: conversation.zoom,
                        printer: conversation.printer,
                        openContact: { address in Task { await conversation.openCard(address) } },
                        needsWhole: { conversation.redraw() },
                        scripts: conversation.pageScripts(),
                        menu: { await PageMenuBuilder.menu(for: $0, conversation: conversation, host: host) },
                        preview: { conversation.linkPreview(href: $0, text: $1) },
                        request: { conversation.pageRequest($0) })
                    if !conversation.attachments.isEmpty {
                        Files(conversation: conversation)
                    }
                }
            }
        }
        // Rust says whether the thread shown is a queued message, and its
        // card follows each page and patch: the line ages as the hour nears.
        .task(id: [conversation.page?.id ?? 0, conversation.patch?.id ?? 0]) {
            await conversation.refreshQueued()
        }
        .popover(
            item: Binding(get: { conversation.card }, set: { if $0 == nil { conversation.closeCard() } }),
            arrowEdge: .top
        ) { card in
            SenderPopover(card: card) { address in
                conversation.closeCard()
                mailto(mailtoURI(for: address))
            }
        }
        .alert(
            tr("Load Images from Multiple Senders?"),
            isPresented: Binding(
                get: { conversation.imageQuestion != nil },
                set: { if !$0 { conversation.answerImages(false) } }),
            presenting: conversation.imageQuestion
        ) { _ in
            Button(tr("Cancel"), role: .cancel) { conversation.answerImages(false) }
            Button(tr("Load Images")) { conversation.answerImages(true) }
        } message: { senders in
            Text(
                fill(
                    tr("This loads remote images from more than one email address in this conversation. Each sender may learn when you opened their mail.\n\n{senders}"),
                    ["senders": senders.map { $0.isEmpty ? tr("Unknown Sender") : $0 }.joined(separator: "\n")]))
        }
    }
}

/// The files the messages on screen list.
private struct Files: View {
    let conversation: Conversation

    var body: some View {
        ScrollView(.horizontal) {
            HStack {
                ForEach(conversation.attachments, id: \.id) { item in
                    Button {
                        Task { await conversation.preview(item) }
                    } label: {
                        Label(item.filename, systemImage: "paperclip")
                    }
                    .help(item.filename)
                    .contextMenu {
                        Button(tr("Save As…")) { Task { await conversation.save(item) } }
                    }
                }
            }
            .padding(8)
        }
        .background(.bar)
    }
}

/// A line at the bottom of the window that goes after a few seconds,
/// with Undo while the action it speaks of can be taken back.
struct ToastBar: View {
    let text: String?
    let canUndo: Bool
    var button: MainModel.ToastButton?
    let undo: @MainActor () async -> Void
    let dismiss: @MainActor () -> Void

    var body: some View {
        if let text {
            HStack {
                Text(text)
                if canUndo {
                    Button(tr("Undo")) { Task { await undo() } }
                }
                if let button {
                    Button(button.title) {
                        button.action()
                        dismiss()
                    }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(.regularMaterial, in: Capsule())
            .padding()
            .task(id: text) {
                try? await Task.sleep(for: .seconds(button == nil ? 6 : 10))
                dismiss()
            }
        }
    }
}
