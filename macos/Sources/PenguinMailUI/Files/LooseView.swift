import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// A message read from a file, or attached to another, in a window of its
/// own: the page as the reading pane shows it, titled by the subject over
/// where the message came from, with a toolbar that answers it.
public struct LooseView: View {
    let model: LooseModel
    @Environment(\.colorScheme) private var colorScheme

    public init(model: LooseModel) {
        self.model = model
    }

    public var body: some View {
        ConversationView(conversation: model.conversation) { link in
            Task { await model.mailto(link) }
        }
        .overlay(alignment: .bottom) {
            ToastBar(
                text: model.toast, turn: model.toastTurn, canUndo: false, undo: {}, dismiss: { model.dismissToast() })
        }
        .toolbar {
            ToolbarItemGroup(placement: .primaryAction) {
                ForEach([MainAction.reply, .replyAll, .forward]) { answer($0) }
            }
        }
        .focusedSceneValue(\.menuTarget, model)
        .navigationTitle(model.title)
        .navigationSubtitle(model.subtitle)
        .onChange(of: colorScheme, initial: true) {
            model.theme = colorScheme == .dark ? .dark : .light
        }
    }

    /// Reply, Reply All or Forward: off when the app has no account to
    /// send from.
    private func answer(_ action: MainAction) -> some View {
        let title = action.title(flagged: false, unread: false)
        return Button {
            Task {
                switch action {
                case .reply: await model.respond(.reply)
                case .replyAll: await model.respond(.replyAll)
                default: await model.respond(.forward)
                }
            }
        } label: {
            Label(title, systemImage: action.symbol(flagged: false, unread: false))
        }
        .disabled(!model.answerable)
        .help(title)
        .accessibilityLabel(title)
    }
}

/// What a window says when its file will not open: the app's icon, the
/// title and why.
public struct FileProblemView: View {
    let name: String
    let reason: String

    public init(name: String, reason: String) {
        self.name = name
        self.reason = reason
    }

    public var body: some View {
        ContentUnavailableView {
            Label(tr("Could Not Open This File"), systemImage: "exclamationmark.triangle")
        } description: {
            Text(reason)
        }
        .frame(minWidth: 360, minHeight: 200)
        .navigationTitle(name.isEmpty ? tr("Message") : name)
    }
}
