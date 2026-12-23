import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The main window: mailboxes, the conversations in one, and the one open.
public struct MainView: View {
    let model: MainModel
    @Environment(\.colorScheme) private var colorScheme
    @State private var visibility = NavigationSplitViewVisibility.all
    /// Whether the search field of the Calendar or Contacts has the cursor.
    /// Mail keeps its own in the model.
    @State private var searchShown = false
    /// Where the space switch stands: the title bar, or the sidebar's top.
    @State private var titlebar = TitlebarSwitch()

    public init(model: MainModel) {
        self.model = model
    }

    public var body: some View {
        Group {
            if model.spaces.shown == .calendar {
                CalendarSpace(model: model, searchShown: $searchShown)
            } else if model.spaces.shown == .contacts {
                ContactsSpace(model: model, searchShown: $searchShown)
            } else if model.spaces.shown == .tasks {
                TasksSpace(model: model, searchShown: $searchShown)
            } else {
                mailSpace
            }
        }
        .modifier(SpaceSearch(model: model, shown: $searchShown))
        .onChange(of: model.spaces.shown) { searchShown = false }
        .modifier(MainHosts(model: model))
        .environment(titlebar)
        .titlebarSwitch(model.spaces, model.season, titlebar)
        // The assistant docks as the trailing inspector. Detached, it has
        // a window of its own and none shows here.
        .inspector(
            isPresented: Binding(
                get: { model.assistant.place == .docked },
                set: { if !$0, model.assistant.place == .docked { model.assistant.hide() } })
        ) {
            AssistantPane(model: model.assistant)
                .inspectorColumnWidth(min: 300, ideal: 360, max: 560)
        }
        // What the window shows is what the assistant's tools read as "on
        // screen".
        .onChange(of: model.onScreen, initial: true) {
            model.assistant.report(model.onScreen)
        }
        .onChange(of: colorScheme, initial: true) {
            model.theme = colorScheme == .dark ? .dark : .light
        }
        .overlay(alignment: .bottom) {
            ToastBar(
                text: model.toast, canUndo: model.toastCanUndo, button: model.toastButton,
                undo: { await model.undo() }, dismiss: { model.dismissToast() })
        }
        .modifier(SeasonColor(accent: model.season.dress?.accent))
        .task { await model.start() }
    }

    /// Mail: mailboxes, the conversations in one, and the one open.
    private var mailSpace: some View {
        NavigationSplitView(columnVisibility: $visibility) {
            Sidebar(model: model)
                .navigationSplitViewColumnWidth(min: 246, ideal: 250, max: 320)
        } content: {
            ThreadList(model: model)
                .navigationSplitViewColumnWidth(min: 260, ideal: 340, max: 480)
                .lateToolbar { ListToolbar(model: model) }
        } detail: {
            Group {
                if model.selected.count > 1 {
                    ManySelected(model: model)
                } else {
                    ConversationView(
                        conversation: model.conversation, host: model,
                        queuedPress: { model.pressQueued($0) },
                        palette: model.listLook?.palette ?? [],
                        analysis: AnalysisActions(
                            title: { model.assistant.title(of: $0) },
                            run: { kind in Task { await model.assistant.analyze(kind) } }),
                        season: model.season.dress
                    ) { link in
                        Task { await model.mailto(link) }
                    }
                }
            }
            // On the detail column, where the room is: on the split view the
            // system sets the items in the strip above the sidebar and puts
            // all but four behind the double arrow.
            .lateToolbar { MainToolbar(model: model) }
        }
        // One at a time shows the conversation alone once one is open. A
        // three column split has no list-only state, so before that the
        // list shows beside the empty reader.
        .onChange(of: model.columns, initial: true) {
            visibility = model.columns == .reader ? .detailOnly : .all
        }
    }
}

/// The one search field of the window, at the trailing end of the toolbar,
/// for whichever space shows. Each space used to carry its own, and the
/// toolbar took the new one in before it let the old one go: AppKit threw
/// "already contains an item with the identifier com.apple.SwiftUI.search"
/// and took the app down on the way from one space to another. With one
/// field the toolbar keeps it, and only the words in it change.
///
/// Mail's searches the mailbox's account, or every account when the mailbox
/// spans them. Contacts hides it while Rust's list shows words instead of
/// rows.
private struct SpaceSearch: ViewModifier {
    let model: MainModel
    let shown: Binding<Bool>

    func body(content: Content) -> some View {
        let contacts = model.contacts
        let space = model.spaces.shown
        content
            .searchable(
                text: Binding(
                    get: {
                        switch space {
                        case .calendar: model.calendar.searchText
                        case .contacts: contacts.searchText
                        case .tasks: model.tasks.searchText
                        default: model.searchText
                        }
                    },
                    set: {
                        switch space {
                        case .calendar: model.calendar.search($0)
                        case .contacts: contacts.search($0)
                        case .tasks: model.tasks.search($0)
                        default: model.searchText = $0
                        }
                    }),
                isPresented: Binding(
                    get: { space == .mail ? model.searching : shown.wrappedValue },
                    set: { if space == .mail { model.searching = $0 } else { shown.wrappedValue = $0 } }),
                placement: .toolbar,
                prompt: Text(prompt(space))
            )
            .searchSuggestions {
                if space == .mail {
                    ForEach(model.suggestions, id: \.query) { suggestion in
                        Text(suggestion.label).searchCompletion(suggestion.query)
                    }
                }
            }
            .onSubmit(of: .search) { if space == .mail { model.submitSearch() } }
    }

    private func prompt(_ space: SpaceKind) -> String {
        switch space {
        case .calendar: tr("Search the Calendar")
        case .contacts: model.contacts.list?.placeholder ?? tr("Search contacts")
        case .tasks: tr("Search tasks and people")
        default: tr("Search mail")
        }
    }
}

/// What hangs off the whole window, whichever space shows: the permission
/// alert, the question a change of an event asks, the sidebar's and
/// folders' alerts, the sheets, Rust's question before Delete Forever, and
/// the menu bar's target. These sat on the mail columns alone, so a
/// question the calendar asked had nowhere to appear.
private struct MainHosts: ViewModifier {
    let model: MainModel

    func body(content: Content) -> some View {
        content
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
        // A rule change that waited would replace the person's own
        // script: Cancel is the default, as in the GTK app.
        .alert(
            model.replaceAsk?.heading ?? "",
            isPresented: Binding(get: { model.replaceAsk != nil }, set: { _ in }),
            presenting: model.replaceAsk
        ) { ask in
            Button(tr("Cancel"), role: .cancel) { Task { await model.answerReplace(ask, false) } }
            Button(tr("Replace"), role: .destructive) { Task { await model.answerReplace(ask, true) } }
        } message: { ask in
            Text(ask.body)
        }
        .eventQuestion(model.eventChanges)
        .modifier(SidebarMenuAlerts(model: model))
        .modifier(FolderAlerts(model: model))
        .sheet(item: Bindable(model).reminding) { ask in RemindSheet(model: model, ask: ask) }
        // Rust's question before Delete Forever, or before a trash from a
        // smart mailbox takes its Sent messages too.
        .background {
            QuestionAlert(
                question: model.question, remember: Bindable(model).rememberAnswer,
                answer: { yes in await model.answer(yes) })
        }
        .sheet(item: Bindable(model.accountSheets).naming) { sheet in AccountNamingSheet(sheets: model.accountSheets, sheet: sheet) }
        .sheet(item: Bindable(model.accountSheets).removing) { sheet in AccountRemovalSheet(sheets: model.accountSheets, sheet: sheet) }
        .focusedSceneValue(\.menuTarget, model)
    }
}

/// Rust's question before a step that goes further than the press: the
/// verb may destroy, so the button says so, and Cancel is the default. A
/// question with a check box, such as Don't Ask Again for This Smart
/// Mailbox, carries it as the system's suppression box. It hangs off a
/// view of its own, so the box reaches no other alert of the window.
struct QuestionAlert: View {
    let question: QuestionData?
    @Binding var remember: Bool
    let answer: @MainActor (Bool) async -> Void

    var body: some View {
        if let label = question?.remember {
            alert.dialogSuppressionToggle(Text(label), isSuppressed: $remember)
        } else {
            alert
        }
    }

    private var alert: some View {
        Color.clear
            .alert(
                question?.heading ?? "",
                isPresented: Binding(get: { question != nil }, set: { _ in }),
                presenting: question
            ) { question in
                Button(tr("Cancel"), role: .cancel) { Task { await answer(false) } }
                Button(question.verb, role: question.destructive ? .destructive : nil) {
                    Task { await answer(true) }
                }
            } message: { question in
                Text(question.body)
            }
    }
}
