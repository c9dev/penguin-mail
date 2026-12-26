import PenguinMailFFI
import PenguinMailModel
import SwiftUI
import UniformTypeIdentifiers

/// The assistant: a header, the chat (or what to do first when there is no
/// connection to ask), and the box a question is typed in. The same view
/// is the main window's inspector and the detached window's content.
public struct AssistantPane: View {
    let model: AssistantModel
    private var draft: String {
        get { model.draft }
        nonmutating set { model.draft = newValue }
    }
    private var draftBinding: Binding<String> {
        Binding(get: { model.draft }, set: { model.draft = $0 })
    }
    @State private var boxHeight: CGFloat = 30
    @State private var choosingModel = false
    @State private var choosingTools = false
    @State private var attaching = false

    public init(model: AssistantModel) {
        self.model = model
    }

    public var body: some View {
        VStack(spacing: 0) {
            header
            Divider()
            content.frame(maxWidth: .infinity, maxHeight: .infinity)
            if !model.setup {
                Divider()
                composer
            }
        }
        .frame(maxHeight: .infinity, alignment: .top)
        // What the chat says when its window is where the person is, as
        // when a Google service is switched off. Docked, the main window
        // says it instead.
        .overlay(alignment: .bottom) {
            ToastBar(
                text: model.toast, turn: model.toastTurn, canUndo: false, button: model.toastButton, undo: {},
                dismiss: { model.dismissToast() })
        }
        .environment(
            \.openURL,
            OpenURLAction { url in
                model.link(clicked: url)
                return .handled
            }
        )
        .alert(
            tr("Open this link?"),
            isPresented: Binding(
                get: { model.pendingLink != nil }, set: { if !$0 { model.cancelLink() } }),
            presenting: model.pendingLink
        ) { _ in
            Button(tr("Cancel"), role: .cancel) { model.cancelLink() }
            Button(tr("Open")) { model.confirmLink() }
        } message: { url in
            Text(url.absoluteString)
        }
        .onAppear {
            model.announce = { text in
                AccessibilityNotification.Announcement(text).post()
            }
        }
        .task { await model.start() }
    }

    // MARK: Header

    private var header: some View {
        HStack(spacing: 6) {
            Button {
                choosingModel = true
            } label: {
                HStack(spacing: 4) {
                    Text(model.model.isEmpty ? tr("Choose a Model") : model.model)
                        .lineLimit(1)
                    Image(systemName: "chevron.down").font(.caption2)
                }
            }
            .buttonStyle(.plain)
            .help(tr("Choose a Model"))
            .accessibilityLabel(tr("Choose a Model"))
            .accessibilityValue(model.model)
            .popover(isPresented: $choosingModel) {
                if let words = model.words {
                    ModelMenu(model: model, words: words) { choosingModel = false }
                }
            }
            Spacer()
            headerButton(tr("Tools"), "wrench.and.screwdriver") { choosingTools = true }
                .popover(isPresented: $choosingTools) {
                    if let words = model.words { ToolsPopover(model: model, words: words) }
                }
            headerButton(tr("New Chat"), "square.and.pencil") { model.newChat() }
                .disabled(model.running || model.entries.isEmpty)
            if model.place == .detached {
                headerButton(tr("Dock"), "rectangle.righthalf.inset.filled") { model.dock() }
            } else {
                headerButton(tr("Detach"), "macwindow.badge.plus") { model.detach() }
            }
            headerButton(tr("Close"), "xmark") { model.hide() }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    private func headerButton(_ title: String, _ icon: String, _ action: @escaping () -> Void)
        -> some View
    {
        Button(action: action) { Image(systemName: icon) }
            .buttonStyle(.borderless)
            .help(title)
            .accessibilityLabel(title)
    }

    // MARK: Content

    @ViewBuilder private var content: some View {
        if model.setup, let words = model.words {
            SetupView(model: model, words: words)
        } else if model.entries.isEmpty, model.starters, let words = model.words {
            Starters(model: model, words: words)
        } else if model.entries.isEmpty, let words = model.words {
            Text(words.intro).foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, maxHeight: .infinity).padding()
        } else {
            TranscriptView(model: model)
        }
    }

    // MARK: The box

    private var composer: some View {
        VStack(alignment: .leading, spacing: 6) {
            if !model.chips.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack {
                        ForEach(Array(model.chips.enumerated()), id: \.offset) { index, chip in
                            HStack(spacing: 4) {
                                Image(systemName: "paperclip").accessibilityHidden(true)
                                Text(chip.name).lineLimit(1)
                                Button {
                                    model.unattach(index)
                                } label: {
                                    Image(systemName: "xmark.circle.fill")
                                }
                                .buttonStyle(.borderless)
                                .accessibilityLabel("\(tr("Remove")) \(chip.name)")
                            }
                            .padding(.horizontal, 8).padding(.vertical, 3)
                            .background(.quaternary, in: Capsule())
                        }
                    }
                }
            }
            HStack(alignment: .bottom, spacing: 6) {
                headerButton(tr("Attach"), "paperclip") { attaching = true }
                    .fileImporter(
                        isPresented: $attaching, allowedContentTypes: [.item],
                        allowsMultipleSelection: true
                    ) { result in
                        if case .success(let urls) = result { model.attach(urls.map(\.path)) }
                    }
                ZStack(alignment: .topLeading) {
                    QuestionBox(
                        text: draftBinding, height: $boxHeight,
                        label: model.words?.placeholder ?? tr("Ask Penguin Mail")
                    ) { sendDraft() }
                    .frame(height: boxHeight)
                    if draft.isEmpty {
                        Text(model.words?.placeholder ?? tr("Ask Penguin Mail"))
                            .foregroundStyle(.tertiary)
                            .padding(.horizontal, 9).padding(.vertical, 4)
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                    }
                }
                .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: 8))
                switch model.primary {
                case .send:
                    headerButton(tr("Send"), "arrow.up.circle.fill") { sendDraft() }
                        .disabled(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                case .stop:
                    headerButton(tr("Stop"), "stop.circle.fill") { model.stop() }
                }
            }
        }
        .padding(10)
    }

    private func sendDraft() {
        let text = draft
        Task {
            // The box empties only when the question went; one typed while
            // a turn runs stays.
            if await model.send(text), draft == text { draft = "" }
        }
    }
}
