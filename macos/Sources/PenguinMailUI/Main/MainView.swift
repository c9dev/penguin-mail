import PenguinMailFFI
import PenguinMailModel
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
            Group {
                if model.selected.count > 1 {
                    ManySelected(model: model)
                } else {
                    ConversationView(conversation: model.conversation) { link in
                        Task { await model.mailto(link) }
                    }
                }
            }
            .overlay(alignment: .bottom) {
                ToastBar(
                    text: model.toast, canUndo: model.undoToken != nil, button: model.toastButton,
                    undo: { await model.undo() }, dismiss: { model.dismissToast() })
            }
        }
        .toolbar { MainToolbar(model: model) }
        .sheet(item: Bindable(model.accountSheets).naming) { sheet in AccountNamingSheet(sheets: model.accountSheets, sheet: sheet) }
        .sheet(item: Bindable(model.accountSheets).removing) { sheet in AccountRemovalSheet(sheets: model.accountSheets, sheet: sheet) }
        // Mail's search field, at the trailing end of the toolbar. It
        // searches the mailbox's account, or every account when the
        // mailbox spans them.
        .searchable(
            text: Binding(get: { model.searchText }, set: { model.searchText = $0 }),
            placement: .toolbar, prompt: Text(tr("Search mail"))
        )
        .onSubmit(of: .search) { model.submitSearch() }
        .background {
            // Command-O opens the conversation shown in a window of its
            // own. Mail keeps Open in New Window in menus rather than the
            // toolbar, so the key has a button that nobody sees.
            Button(tr("Open in New Window")) { model.openInWindow() }
                .keyboardShortcut("o", modifiers: .command)
                .disabled(model.selection == nil)
                .opacity(0)
                .frame(width: 0, height: 0)
                .accessibilityHidden(true)
        }
        .onChange(of: colorScheme, initial: true) {
            model.theme = colorScheme == .dark ? .dark : .light
        }
        .task { await model.start() }
    }
}
