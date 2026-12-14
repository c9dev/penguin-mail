import PenguinMailFFI
import SwiftUI

/// The main window: mailboxes, the conversations in one, and the one open.
public struct MainView: View {
    let model: MainModel
    @Environment(\.colorScheme) private var colorScheme

    public init(model: MainModel) {
        self.model = model
    }

    public var body: some View {
        NavigationSplitView {
            Sidebar(model: model)
                .navigationSplitViewColumnWidth(min: 160, ideal: 200, max: 280)
        } content: {
            ThreadList(model: model)
                .navigationSplitViewColumnWidth(min: 260, ideal: 340, max: 480)
        } detail: {
            ConversationView(model: model)
        }
        .toolbar { MainToolbar(model: model) }
        .onChange(of: colorScheme, initial: true) {
            model.theme = colorScheme == .dark ? .dark : .light
        }
        .task { await model.start() }
    }
}
