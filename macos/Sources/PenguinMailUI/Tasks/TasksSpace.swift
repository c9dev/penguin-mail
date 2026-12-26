import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Tasks beside the sidebar: the views and the lists at the left, then the
/// tasks of the one chosen, with the entry above them, and the open task at
/// the right.
struct TasksSpace: View {
    let model: MainModel
    @Binding var searchShown: Bool

    var body: some View {
        let tasks = model.tasks
        NavigationSplitView {
            TasksSidebar(model: model)
                .navigationSplitViewColumnWidth(min: 246, ideal: 250, max: 320)
        } detail: {
            TasksContent(tasks: tasks, palette: model.listLook?.palette ?? [])
        }
        .onChange(of: tasks.searchRequested) { searchShown = true }
        .sheet(item: Bindable(tasks).naming) { naming in TaskListNameSheet(tasks: tasks, naming: naming) }
        .alert(
            tasks.deleting?.words.heading ?? "",
            isPresented: Binding(get: { tasks.deleting != nil }, set: { _ in }),
            presenting: tasks.deleting?.words
        ) { asked in
            Button(tr("Cancel"), role: .cancel) { tasks.answerDelete(false) }
            Button(asked.delete, role: .destructive) { tasks.answerDelete(true) }
        } message: { asked in
            Text(asked.body)
        }
        .task { await tasks.open() }
        .navigationTitle(tr("Tasks"))
        .toolbar(removing: .title)
    }
}

/// The menu of the list on screen, and New List, on the title's line.
struct TasksMore: View {
    let tasks: TasksModel

    var body: some View {
        Menu {
            if case .list(let id) = tasks.page?.filter,
                let list = tasks.page?.lists.first(where: { $0.filter == .list(id: id) })
            {
                TaskListMenu(tasks: tasks, id: id, list: list)
                Divider()
            }
            Button(tr("New List")) { tasks.naming = TaskListNaming() }
        } label: {
            Image(systemName: "ellipsis.circle").font(.title2)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .help(tr("More"))
        .accessibilityLabel(tr("More"))
    }
}

/// The list, and the open task beside it. A narrow window shows one at a
/// time.
struct TasksContent: View {
    let tasks: TasksModel
    var palette: [String] = []

    var body: some View {
        GeometryReader { room in
            let narrow = room.size.width < 700
            HStack(spacing: 0) {
                if !(narrow && tasks.page?.open != nil) {
                    TaskList(tasks: tasks, narrow: narrow)
                }
                if let open = tasks.page?.open {
                    if !narrow { Divider() }
                    TaskPane(tasks: tasks, task: open, narrow: narrow)
                        .frame(width: narrow ? nil : (room.size.width < 832 ? 330 : 380))
                }
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) { TasksLane(tasks: tasks) }
        .onExitCommand { tasks.escape(inEntry: false) }
    }
}

/// What just happened, with Undo while there is something to take back.
struct TasksLane: View {
    let tasks: TasksModel

    var body: some View {
        if let lane = tasks.lane {
            HStack(spacing: 12) {
                Text(lane.words).lineLimit(2)
                if lane.undo {
                    Button(tr("Undo")) { Task { await tasks.undo() } }
                        .accessibilityHint(lane.words)
                }
            }
            .padding(.horizontal, 16).padding(.vertical, 9)
            .glassEffect(in: Capsule())
            .padding(.bottom, 14)
            .accessibilityElement(children: .contain)
            // Each change has a token of its own, so the same words again are
            // read out again.
            .onChange(of: lane, initial: true) { _, now in Spoken.say(now.words) }
            .transition(.move(edge: .bottom).combined(with: .opacity))
        }
    }
}

/// A list's name: for a new one, or another for one there is.
struct TaskListNameSheet: View {
    let tasks: TasksModel
    let naming: TaskListNaming
    @State private var name = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(naming.list == nil ? tr("New List") : tr("Rename List")).font(.headline)
            TextField(tr("Name"), text: $name)
            HStack {
                Spacer()
                Button(tr("Cancel")) { tasks.naming = nil }.keyboardShortcut(.cancelAction)
                Button(naming.list == nil ? tr("Create") : tr("Rename")) { tasks.rename(to: name) }
                    .buttonStyle(.borderedProminent).seasonFilled()
                    .keyboardShortcut(.defaultAction)
                    .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .padding(20)
        .frame(width: 320)
        .onAppear { name = naming.name }
    }
}
