import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// A conversation in a window of its own: the page as the reading pane
/// shows it, under a toolbar that acts on it, titled by its subject.
public struct MessageView: View {
    let model: MessageModel
    @Environment(\.colorScheme) private var colorScheme

    public init(model: MessageModel) {
        self.model = model
    }

    public var body: some View {
        ConversationView(
            conversation: model.conversation,
            analysis: model.canAnalyze
                ? AnalysisActions(
                    title: { model.analysisTitle($0) }, run: { kind in model.analyze?(kind) })
                : nil
        ) { link in
            Task { await model.mailto(link) }
        }
        .overlay(alignment: .bottom) {
            ToastBar(
                text: model.toast, canUndo: model.undoToken != nil,
                undo: { await model.undo() }, dismiss: { model.dismissToast() })
        }
        .background {
            QuestionAlert(
                question: model.question, remember: Bindable(model).rememberAnswer,
                answer: { yes in await model.answer(yes) })
        }
        .toolbar { MessageToolbar(model: model) }
        .focusedSceneValue(\.menuTarget, model)
        .navigationTitle(model.title)
        .onChange(of: colorScheme, initial: true) {
            model.theme = colorScheme == .dark ? .dark : .light
        }
    }
}
