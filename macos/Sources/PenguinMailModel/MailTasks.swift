import Foundation
import Observation
import PenguinMailFFI

/// New Task on a message, while its popover is up. Rust read the name and
/// the day from the mail; the person changes what they like.
@MainActor @Observable
public final class NewTaskForm: Identifiable {
    public let key: ThreadKey
    public let data: NewTaskData
    public var title: String
    public var day: String?
    public var list: Int64

    init(key: ThreadKey, data: NewTaskData) {
        self.key = key
        self.data = data
        title = data.title
        day = data.day
        list = data.lists.first?.id ?? 0
    }

    public var canAdd: Bool { !title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
}

extension Conversation {
    /// Reads the open tasks made from the conversation shown. An answer for
    /// one the person has left is dropped.
    public func readTasks() async {
        guard let key, !isLoose else { return }
        taskTicket += 1
        let mine = taskTicket
        let found = (try? await mail.taskStrips(key: key)) ?? []
        guard mine == taskTicket, self.key == key else { return }
        if taskStrips != found { taskStrips = found }
    }

    /// Opens New Task for the conversation, filled in from its newest
    /// message.
    public func beginTask() async {
        guard let key, !isLoose, newTask == nil else { return }
        guard let data = (try? await mail.newTask(key: key)) ?? nil else { return }
        guard self.key == key else { return }
        // The message the form was read from, so a reply that arrives while
        // it is open does not take its place.
        let about = ThreadKey(account: key.account, threadId: key.threadId, messageId: data.message)
        newTask = NewTaskForm(key: about, data: data)
    }

    /// Makes the task. The main window says so, with Undo.
    public func addTask() async {
        guard let form = newTask, form.canAdd else { return }
        newTask = nil
        _ = try? await mail.addTask(key: form.key, title: form.title, day: form.day, list: form.list)
    }

    /// Ticks a task from its strip.
    public func tickTask(_ id: Int64) async {
        _ = try? await mail.tickTask(id: id)
    }

    /// What the Add Task button says: the conversation may have one already.
    public var addTaskTitle: String { taskStrips.isEmpty ? tr("Add Task") : tr("Task Added") }
}

extension MainModel {
    /// Reads which conversations have a task still open.
    func readTaskMarks() async {
        guard let found = try? await mail.taskThreads(), !isClosed else { return }
        let marked = Set(found)
        if taskThreads != marked { taskThreads = marked }
    }

    /// Whether the row of `key` carries the task mark.
    public func hasTask(_ key: ThreadKey) -> Bool {
        taskThreads.contains(TaskThreadData(account: key.account, thread: key.threadId))
    }

    /// Shows one task with its pane: from the strip over a conversation, the
    /// calendar or a reminder.
    public func showTask(_ id: Int64) async {
        await spaces.show(.tasks)
        if spaces.shown == .tasks { await tasks.show(task: id) }
    }

    /// A task or a list changed, or the day turned: what shows tasks beside
    /// the page reads them again. The calendar does so by itself.
    func tasksMoved() {
        Task { await readTaskMarks() }
        Task { await conversation.readTasks() }
        tasksChanged()
    }
}
