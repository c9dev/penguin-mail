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
                    ConversationView(
                        conversation: model.conversation, host: model,
                        queuedPress: { model.pressQueued($0) }
                    ) { link in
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
        .alert(
            model.permission?.heading ?? "",
            isPresented: Binding(get: { model.permission != nil }, set: { if !$0 { model.dismissPermission() } }),
            presenting: model.permission
        ) { _ in
            Button(tr("Not Now"), role: .cancel) { model.dismissPermission() }
            Button(tr("Grant Access")) { Task { await model.grantAccess() } }
        } message: { ask in
            Text(ask.body)
        }
        .modifier(SidebarMenuAlerts(model: model))
        .modifier(FolderAlerts(model: model))
        .sheet(item: Bindable(model).reminding) { ask in RemindSheet(model: model, ask: ask) }
        // Rust's question before Delete Forever: the verb destroys, so the
        // button says so, and Cancel is the default.
        .alert(
            model.question?.heading ?? "",
            isPresented: Binding(get: { model.question != nil }, set: { _ in }),
            presenting: model.question
        ) { question in
            Button(tr("Cancel"), role: .cancel) { Task { await model.answer(false) } }
            Button(question.verb, role: question.destructive ? .destructive : nil) {
                Task { await model.answer(true) }
            }
        } message: { question in
            Text(question.body)
        }
        .sheet(item: Bindable(model.accountSheets).naming) { sheet in AccountNamingSheet(sheets: model.accountSheets, sheet: sheet) }
        .sheet(item: Bindable(model.accountSheets).removing) { sheet in AccountRemovalSheet(sheets: model.accountSheets, sheet: sheet) }
        // Mail's search field, at the trailing end of the toolbar. It
        // searches the mailbox's account, or every account when the
        // mailbox spans them.
        .searchable(
            text: Binding(get: { model.searchText }, set: { model.searchText = $0 }),
            placement: .toolbar, prompt: Text(tr("Search mail"))
        )
        .searchSuggestions {
            ForEach(model.suggestions, id: \.query) { suggestion in
                Text(suggestion.label).searchCompletion(suggestion.query)
            }
        }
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
