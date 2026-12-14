import PenguinMailFFI
import SwiftUI

/// The conversation shown, with what sits around it: the question about
/// remote pictures, the files, and the toast.
struct ConversationView: View {
    let model: MainModel
    @Environment(\.openURL) private var openURL

    var body: some View {
        Group {
            if model.selection == nil {
                ContentUnavailableView(tr("No Conversation Selected"), systemImage: "envelope")
            } else {
                VStack(spacing: 0) {
                    if model.imageOffer != nil {
                        HStack {
                            Text(tr("Remote images are hidden to protect your privacy"))
                            Spacer()
                            Button(tr("Load Images")) { Task { await model.loadImages() } }
                        }
                        .padding(8)
                        .background(.bar)
                    }
                    WebPage(
                        page: model.page,
                        patch: model.patch,
                        picture: { try await model.inlinePicture(at: $0) },
                        openLink: { openURL($0) },
                        mailto: { link in Task { await model.mailto(link.absoluteString) } },
                        toggle: { model.toggle(message: $0) },
                        saveAttachment: { id in
                            if let item = model.attachments.first(where: { $0.id == id }) {
                                Task { await model.save(item) }
                            }
                        },
                        needsWhole: { model.redraw() })
                    if !model.attachments.isEmpty {
                        Files(model: model)
                    }
                }
            }
        }
        .overlay(alignment: .bottom) { Toast(model: model) }
        .alert(
            tr("Load Images from Multiple Senders?"),
            isPresented: Binding(
                get: { model.imageQuestion != nil },
                set: { if !$0 { model.answerImages(false) } }),
            presenting: model.imageQuestion
        ) { _ in
            Button(tr("Cancel"), role: .cancel) { model.answerImages(false) }
            Button(tr("Load Images")) { model.answerImages(true) }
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
    let model: MainModel

    var body: some View {
        ScrollView(.horizontal) {
            HStack {
                ForEach(model.attachments, id: \.id) { item in
                    Button {
                        Task { await model.save(item) }
                    } label: {
                        Label(item.filename, systemImage: "paperclip")
                    }
                    .help(tr("Save"))
                }
            }
            .padding(8)
        }
        .background(.bar)
    }
}

/// A line at the bottom of the window that goes after a few seconds.
private struct Toast: View {
    let model: MainModel

    var body: some View {
        if let text = model.toast {
            HStack {
                Text(text)
                if model.undoToken != nil {
                    Button(tr("Undo")) { Task { await model.undo() } }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(.regularMaterial, in: Capsule())
            .padding()
            .task(id: text) {
                try? await Task.sleep(for: .seconds(6))
                model.dismissToast()
            }
        }
    }
}
