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
    /// The nine colors a face's initials sit on, when the window has them.
    var palette: [String] = []
    /// The holiday dressing the main window, whose scene stands in for the
    /// empty pane.
    var season: SeasonData?
    /// A `mailto:` link in a message, for the window to answer.
    let mailto: @MainActor (String) -> Void
    @Environment(\.openURL) private var openURL
    /// `.key` while this window has the keyboard, and never while another
    /// app is in front.
    @Environment(\.controlActiveState) private var active

    // Three steps rather than one: the compiler gives up on an expression
    // this long on a slower machine.
    var body: some View {
        asking
            .popover(
                item: Binding(get: { conversation.card }, set: { if $0 == nil { conversation.closeCard() } }),
                arrowEdge: .top
            ) { card in
                SenderPopover(
                    card: card,
                    palette: palette,
                    unsubscribe: conversation.listBand
                        ? {
                            conversation.closeCard()
                            Task { await conversation.unsubscribe() }
                        } : nil,
                    block: {
                        conversation.closeCard()
                        Task { await conversation.blockSender() }
                    })
            }
            // New Task hangs under the toolbar's button rather than off it: a
            // narrow window keeps that button behind the double arrow, and the
            // Message menu opens the same popover.
            .overlay(alignment: .topTrailing) {
                Color.clear.frame(width: 1, height: 1).padding(.trailing, 90)
                    .popover(item: Bindable(conversation).newTask, arrowEdge: .bottom) { form in
                        NewTaskView(
                            form: form, add: { Task { await conversation.addTask() } },
                            cancel: { conversation.newTask = nil })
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
            // Behind the calendar, in a window without the keyboard or under
            // another app, nobody is looking: a reply is announced then.
            .onAppear { conversation.isViewed = active == .key }
            .onChange(of: active) { conversation.isViewed = active == .key }
            .onDisappear { conversation.isViewed = false }
    }

    /// The mail and the bands above it.
    private var content: some View {
        Group {
            if conversation.key == nil {
                if let season {
                    SeasonPage(dress: season, words: season.reading)
                } else {
                    ContentUnavailableView(tr("No Conversation Selected"), systemImage: "envelope")
                }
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
                    if conversation.find.isOpen {
                        FindBar(find: conversation.find)
                    }
                    if let card = conversation.invitation {
                        EventCard(
                            card: card,
                            model: EventCardActions(
                                answer: { kind, series, note in
                                    Task { await conversation.pressInvitation(kind, series: series, note: note) }
                                },
                                propose: { time, series in
                                    Task { await conversation.proposeInvitation(at: time, series: series) }
                                },
                                add: { target, picked in
                                    Task { await conversation.addInvitation(to: target, picked: picked) }
                                },
                                openInCalendar: { Task { await conversation.openInvitationInCalendar() } },
                                open: { link in
                                    if let url = URL(string: link) { openURL(url) }
                                },
                                showInCalendar: { Task { await conversation.showInCalendar() } },
                                grantAccess: { Task { await conversation.grantCalendarAccess() } }))
                            // What was chosen and typed belongs to one
                            // invitation, not to the next one shown here.
                            .id(InvitationKey(thread: conversation.key, uid: card.uid))
                    }
                    if let note = conversation.cardUndo {
                        CardUndoBar(
                            note: note,
                            undo: { Task { await conversation.undoReport() } },
                            dismiss: { conversation.dismissCardUndo() })
                    }
                    if conversation.listBand {
                        ListBand(
                            unsubscribe: { Task { await conversation.unsubscribe() } },
                            hide: { Task { await conversation.hideListNotice() } })
                    }
                    if let seal = conversation.seal {
                        SealCard(seal: seal)
                    }
                    if let card = conversation.translation {
                        TranslationCard(
                            card: card,
                            translate: { conversation.translate() },
                            never: { language in Task { await conversation.neverTranslate(language) } })
                    }
                    if let note = conversation.neverNote {
                        NeverTranslatedNote(
                            note: note,
                            undo: { Task { await conversation.undoNeverTranslate() } },
                            dismiss: { conversation.dismissNeverNote() })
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
                    if !conversation.taskStrips.isEmpty {
                        TaskStrips(conversation: conversation)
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
                        answerReceipt: { id, send in conversation.answerReceipt(id, send: send) },
                        cardAction: { link in Task { await conversation.cardAction(link) } },
                        find: conversation.find,
                        zoom: conversation.zoom,
                        printer: conversation.printer,
                        openContact: { address in Task { await conversation.openCard(address) } },
                        needsWhole: { conversation.redraw() },
                        scripts: conversation.pageScripts(),
                        menu: { await PageMenuBuilder.menu(for: $0, conversation: conversation, host: host) },
                        preview: { conversation.linkPreview(href: $0, text: $1) },
                        request: { conversation.pageRequest($0) },
                        loaded: { conversation.pageLoaded() })
                    if !conversation.attachments.isEmpty {
                        Files(conversation: conversation)
                    }
                }
            }
        }
    }

    /// The content, with the questions its cards and bands ask.
    private var asking: some View {
        content
            // Rust says whether the thread shown is a queued message, and its
            // card follows each page and patch: the line ages as the hour nears.
            .task(id: [conversation.page?.id ?? 0, conversation.patch?.id ?? 0]) {
                await conversation.refreshQueued()
            }
            .sheet(
                item: Binding(get: { conversation.unsubscribing }, set: { _ in })
            ) { question in
                UnsubscribeSheet(question: question, working: conversation.unsubscribeWorking) { yes in
                    Task { await conversation.answerUnsubscribe(yes) }
                }
            }
            .alert(
                conversation.declining?.line ?? "",
                isPresented: Binding(
                    get: { conversation.declining != nil }, set: { if !$0 { conversation.declining = nil } }),
                presenting: conversation.declining
            ) { _ in
                Button(tr("Decline"), role: .destructive) { Task { await conversation.answerDecline(true) } }
                Button(tr("Cancel"), role: .cancel) { Task { await conversation.answerDecline(false) } }
            }
            .alert(
                conversation.blocking?.heading ?? "",
                isPresented: Binding(
                    get: { conversation.blocking != nil }, set: { if !$0 { conversation.dropBlock() } }),
                presenting: conversation.blocking
            ) { question in
                Button(question.verb, role: .destructive) { Task { await conversation.answerBlock(true) } }
                Button(tr("Cancel"), role: .cancel) { Task { await conversation.answerBlock(false) } }
            } message: { question in
                Text(question.body)
            }
            .sheet(
                item: Binding(get: { conversation.pass }, set: { conversation.pass = $0 })
            ) { pass in
                PassSheet(pass: pass) { conversation.pass = nil }
            }
            .sheet(
                item: Binding(get: { conversation.calendarChoice }, set: { conversation.calendarChoice = $0 })
            ) { choice in
                CalendarChoiceSheet(choice: choice) { target in
                    Task { await conversation.addBooking(choice.booking, to: target) }
                } cancel: {
                    conversation.calendarChoice = nil
                }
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

/// The invitation a card shows, in the conversation it shows it in.
private struct InvitationKey: Hashable {
    let thread: ThreadKey?
    let uid: String
}

/// A line at the bottom of the window that goes after a few seconds,
/// with Undo while the action it speaks of can be taken back.
struct ToastBar: View {
    let text: String?
    /// Which line this is. The words alone do not say: two archived one
    /// after the other read the same, and the second has its own Undo.
    let turn: Int
    let canUndo: Bool
    var button: MainModel.ToastButton?
    let undo: @MainActor () async -> Void
    let dismiss: @MainActor () -> Void
    /// How long the line stays. A test shortens it.
    var stay: Duration?

    var body: some View {
        if let text {
            HStack {
                if let holiday = button?.holiday { SeasonMark(holiday: holiday, width: 30) }
                Text(text)
                if canUndo {
                    Button(tr("Undo")) { Task { await undo() } }
                }
                if let button {
                    Button(button.title) {
                        button.action()
                        dismiss()
                    }
                    // A toast that waits for the person can still be put away.
                    if button.lasting {
                        Button { dismiss() } label: { Image(systemName: "xmark") }
                            .buttonStyle(.borderless)
                            .accessibilityLabel(tr("Close"))
                            .help(tr("Close"))
                    }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(.regularMaterial, in: Capsule())
            .padding()
            .task(id: turn) {
                Spoken.say(text)
                if button?.lasting == true { return }
                try? await Task.sleep(for: stay ?? .seconds(button == nil ? 6 : 10))
                // Canceled for the next line, whose time this is not.
                guard !Task.isCancelled else { return }
                dismiss()
            }
        }
    }
}

/// Reads a line out to someone using VoiceOver, for words that show up where
/// the cursor is not: a toast, or why a message did not go.
@MainActor
enum Spoken {
    /// A test listens here.
    static var post: (String) -> Void = { AccessibilityNotification.Announcement($0).post() }

    static func say(_ line: String?) {
        if let line, !line.isEmpty { post(line) }
    }
}
