import Foundation
import Observation
import PenguinMailFFI

/// The Tasks page. Rust reads the store, orders the rows, reads the entry
/// and words everything; this keeps the page it drew, sends the presses in
/// the order they were made, and lets a ticked row fade.
@MainActor @Observable
public final class TasksModel {
    /// The page as Rust drew it last.
    public private(set) var page: TasksPageData?
    /// What just happened, with Undo while Rust offers it.
    public private(set) var lane: TasksLaneData?
    /// What the entry holds.
    public var entry = "" {
        didSet { if entry != oldValue { readEntry() } }
    }
    /// What Rust read in the entry: the day, the time and the list.
    public private(set) var chips: [TaskMarkData] = []
    /// The words in the search field.
    public private(set) var searchText = ""
    /// The name and the notes as they stand in the open task's fields.
    public var title = "" { didSet { if title != oldValue { textChanged() } } }
    public var notes = "" { didSet { if notes != oldValue { textChanged() } } }
    /// The line a new step of the open task is typed in. A step left there
    /// is added as the task closes, another opens or the app quits.
    public var step = ""
    /// The list a rename or a new one is asked for.
    public var naming: TaskListNaming?
    /// Rust's question before a list that holds tasks goes.
    public private(set) var deleting: (id: Int64, words: TaskListQuestionData)?
    /// A key asked for the entry, which takes the cursor once it is there.
    public var entryWanted = false
    /// Counts the times a key asked for the search.
    public private(set) var searchRequested = 0

    /// The colors a list can take.
    public let colors: [TaskColorData]

    /// Shows the conversation a task came from, and replies when asked. The
    /// host sets it.
    @ObservationIgnored public var openMail: (ThreadKey, Bool) -> Void = { _, _ in }

    /// How long a ticked row stays before it goes, how long the typing
    /// pauses before it is saved, and how long a lane's seconds last. A test
    /// shortens them.
    @ObservationIgnored var linger: Duration = .milliseconds(450)
    @ObservationIgnored var pause: Duration = .milliseconds(800)
    @ObservationIgnored var laneClock: (UInt32) -> Duration = { .seconds($0) }

    private let mail: PenguinMail
    @ObservationIgnored private var handle: TasksHandle?
    @ObservationIgnored private var bridge: TasksBridge?
    @ObservationIgnored private var closed = true
    @ObservationIgnored private var opening: Task<Void, Never>?
    @ObservationIgnored private var chain: Task<Void, Never>?
    @ObservationIgnored private var laneTimer: Task<Void, Never>?
    @ObservationIgnored private var typing: Task<Void, Never>?
    @ObservationIgnored private var fading: Set<Int64> = []
    @ObservationIgnored private var entryTicket = 0
    @ObservationIgnored private var searchTicket = 0
    /// The task whose text the fields hold, with the text Rust last gave.
    @ObservationIgnored private var editing: (id: Int64, title: String, notes: String)?
    /// The open task's text as Rust drew it last.
    @ObservationIgnored private var drawn: (title: String, notes: String)?

    public init(mail: PenguinMail) {
        self.mail = mail
        colors = mail.taskColors()
    }

    /// Opens the page, which then reads and draws. One already open stays.
    public func open() async {
        closed = false
        guard handle == nil else { return }
        // A second caller waits for the open under way, so what it asks of
        // the page next has a page to go to.
        let going = opening ?? Task { await openHandle() }
        opening = going
        await going.value
        if opening == going { opening = nil }
    }

    private func openHandle() async {
        let bridge = TasksBridge()
        bridge.model = self
        guard let opened = try? await mail.openTasks(sink: bridge) else { return }
        guard !closed else {
            opened.close()
            return
        }
        self.bridge = bridge
        handle = opened
    }

    /// Closes the page. Text still being typed is saved, and every call sent
    /// so far reaches Rust before the page goes.
    public func close() {
        saveText()
        commitStep()
        closed = true
        for timer in [laneTimer, typing] { timer?.cancel() }
        (laneTimer, typing) = (nil, nil)
        if let going = handle {
            let last = chain
            chain = Task {
                await last?.value
                going.close()
            }
        }
        handle = nil
        bridge = nil
        page = nil
        lane = nil
        editing = nil
        drawn = nil
        fading = []
    }

    /// Sends one call to Rust after every earlier one. A page that closes
    /// in the meantime still takes it.
    @discardableResult
    private func send(_ call: @escaping @MainActor (TasksHandle) async -> Void) -> Task<Void, Never> {
        let (previous, open) = (chain, handle)
        let next = Task { @MainActor [weak self] in
            await previous?.value
            guard let handle = open ?? self?.handle else { return }
            await call(handle)
        }
        chain = next
        return next
    }

    /// Waits until Rust has answered every call sent so far.
    public func settled() async { await chain?.value }

    // Moving around

    public func show(_ filter: TaskFilterKind) {
        saveText()
        commitStep()
        searchText = ""
        send { _ = try? await $0.show(filter: filter) }
    }

    public func open(_ id: Int64?) {
        guard id != page?.open?.id else { return }
        saveText()
        commitStep()
        send { _ = try? await $0.open(id: id) }
    }

    /// Shows one task with its pane, from a reminder, the calendar or the
    /// strip over a conversation.
    public func show(task id: Int64) async {
        await open()
        saveText()
        if id != editing?.id { commitStep() }
        searchText = ""
        await send { _ = try? await $0.showTask(id: id) }.value
    }

    /// The search field changed. Only the newest words matter.
    public func search(_ text: String) {
        guard text != searchText else { return }
        searchText = text
        searchTicket += 1
        let mine = searchTicket
        send { [weak self] handle in
            guard self?.searchTicket == mine else { return }
            _ = try? await handle.search(query: text.isEmpty ? nil : text)
        }
    }

    public func dayChanged() {
        send { _ = try? await $0.reload() }
    }

    // The entry

    private func readEntry() {
        entryTicket += 1
        let (mine, text) = (entryTicket, entry)
        guard !text.trimmingCharacters(in: .whitespaces).isEmpty else {
            chips = []
            return
        }
        send { [weak self] handle in
            guard self?.entryTicket == mine else { return }
            let read = (try? await handle.chips(text: text)) ?? []
            if self?.entryTicket == mine { self?.chips = read }
        }
    }

    /// Makes the task the entry holds. The entry empties at once, so a second
    /// Return makes no second task and the next one can be typed. Text that
    /// made none comes back, unless something else was typed since.
    public func add() {
        let text = entry
        guard !text.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        entry = ""
        send { [weak self] handle in
            let made = (try? await handle.add(text: text)) ?? false
            if !made, self?.entry.isEmpty == true { self?.entry = text }
        }
    }

    // Changing

    public func tick(_ id: Int64) {
        saveText()
        send { _ = try? await $0.tick(id: id) }
    }

    public func moveToTomorrow(_ id: Int64) {
        send { _ = try? await $0.moveToTomorrow(id: id) }
    }

    /// Moves a task to `day`, "YYYY-MM-DD", or takes its date away.
    public func move(_ id: Int64, to day: String?) {
        saveText()
        send { _ = try? await $0.moveTo(id: id, day: day) }
    }

    public func overdueToToday() {
        send { _ = try? await $0.overdueToToday() }
    }

    public func edit(_ edit: TaskEditData) {
        guard let id = page?.open?.id else { return }
        saveText()
        send { _ = try? await $0.edit(id: id, edit: edit) }
    }

    public func delete(_ id: Int64) {
        saveText()
        send { _ = try? await $0.delete(id: id) }
    }

    public func undo() async {
        // The press is for the lane on screen now, whatever is still on its
        // way to Rust ahead of it.
        guard let token = lane?.token else { return }
        saveText()
        await send { _ = try? await $0.undo(token: token) }.value
    }

    public var canUndo: Bool { lane?.undo ?? false }

    // The open task's text

    private func textChanged() {
        guard let editing, title != editing.title || notes != editing.notes else { return }
        typing?.cancel()
        let wait = pause
        typing = Task { [weak self] in
            try? await Task.sleep(for: wait)
            guard !Task.isCancelled else { return }
            self?.saveText()
        }
    }

    /// Saves the name and the notes as typed. Every step that leaves the
    /// task calls it, as do a pause in the typing and a quit.
    public func saveText() {
        typing?.cancel()
        typing = nil
        guard let was = editing, title != was.title || notes != was.notes else { return }
        editing = (was.id, title, notes)
        let edit = TaskEditData.text(title: title, notes: notes)
        send { _ = try? await $0.edit(id: was.id, edit: edit) }
    }

    /// Adds the step typed in the step line to the task whose fields hold
    /// it: Return does, and so does every way out of the task, so a step
    /// typed but not entered is not lost.
    public func commitStep() {
        let typed = step.trimmingCharacters(in: .whitespacesAndNewlines)
        step = ""
        guard !typed.isEmpty, let id = editing?.id else { return }
        send { _ = try? await $0.edit(id: id, edit: .addStep(title: typed)) }
    }

    /// Return in the name: saves it, and an empty one goes back to what it
    /// was.
    public func endTitle() {
        if title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, let was = page?.open?.title {
            title = was
        }
        saveText()
    }

    // The lists

    public func rename(to name: String) {
        guard let naming else { return }
        self.naming = nil
        if let id = naming.list {
            send { _ = try? await $0.renameList(id: id, name: name) }
        } else {
            send { _ = try? await $0.newList(name: name) }
        }
    }

    public func color(_ id: Int64, _ hue: Int) {
        send { _ = try? await $0.colorList(id: id, hue: UInt32(hue)) }
    }

    /// Deletes a list, after Rust's question when it holds tasks.
    public func delete(list id: Int64) {
        send { [weak self] handle in
            if let words = (try? await handle.deleteListQuestion(id: id)) ?? nil {
                self?.deleting = (id, words)
            } else {
                _ = try? await handle.deleteList(id: id)
            }
        }
    }

    public func answerDelete(_ yes: Bool) {
        guard let asked = deleting else { return }
        deleting = nil
        if yes { send { _ = try? await $0.deleteList(id: asked.id) } }
    }

    // The message

    /// Opens the message a task came from, or replies to it. Rust says in
    /// the lane when it is gone.
    public func openMessage(_ id: Int64, reply: Bool) {
        saveText()
        send { [weak self] handle in
            guard let found = (try? await handle.messageOf(id: id)) ?? nil else { return }
            self?.openMail(
                ThreadKey(account: found.account, threadId: found.thread, messageId: nil), reply)
        }
    }

    // The keys

    /// Hands a key press to Rust, which says whether it is one of the page's:
    /// N goes to the entry, Command-F to the search. True when it was, and
    /// the press is not to go on.
    public func letter(_ press: KeyPressData, typing: Bool) -> Bool {
        guard !closed, naming == nil, deleting == nil, let key = mail.tasksKey(press: press, typing: typing) else {
            return false
        }
        switch key {
        case .search: requestSearch()
        case .entry: requestEntry()
        }
        return true
    }

    /// Puts the cursor in the entry, and closes the open task, which covers
    /// it in a narrow window. Done has no entry.
    public func requestEntry() {
        guard page?.takesEntry == true else { return }
        open(nil)
        entryWanted = true
    }

    public func requestSearch() { searchRequested += 1 }

    /// Escape: empties the entry while the cursor is in it, and closes the
    /// open task otherwise.
    public func escape(inEntry: Bool) {
        if inEntry, !entry.isEmpty { entry = "" } else { open(nil) }
    }

    // What Rust says, on the main actor. A closed page hears nothing.

    func heard(page: TasksPageData) {
        guard !closed else { return }
        self.page = page
        if let open = page.open {
            take(open)
        } else {
            editing = nil
            step = ""
            drawn = nil
        }
        for row in page.rows where row.leaving && !fading.contains(row.id) { fade(row.id) }
        fading.formIntersection(page.rows.filter(\.leaving).map(\.id))
    }

    /// Puts the open task's text in the fields. Text typed since Rust drew
    /// the task stays. So does text Rust only tidied, or has yet to read: the
    /// cursor may stand after a space that Rust takes off the end.
    private func take(_ open: TaskPaneData) {
        defer { drawn = (open.title, open.notes) }
        guard let was = editing, let drawn, was.id == open.id else {
            // Another task: a step typed for the one before was added as it
            // left, and none is typed for this one yet.
            if editing?.id != open.id { step = "" }
            editing = (open.id, open.title, open.notes)
            (title, notes) = (open.title, open.notes)
            return
        }
        guard title == was.title, notes == was.notes else { return }
        let tidied = title.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        if open.title != drawn.title, open.title != tidied {
            editing?.title = open.title
            title = open.title
        }
        if open.notes != drawn.notes, open.notes != notes {
            editing?.notes = open.notes
            notes = open.notes
        }
    }

    /// A ticked row stays for a moment, so the tick is seen, then goes.
    private func fade(_ id: Int64) {
        fading.insert(id)
        let wait = linger
        Task { [weak self] in
            try? await Task.sleep(for: wait)
            // An Undo in the meantime took the row off the way out.
            guard let self, fading.contains(id) else { return }
            send { _ = try? await $0.gone(id: id) }
        }
    }

    func heard(lane: TasksLaneData?) {
        guard !closed else { return }
        self.lane = lane
        laneTimer?.cancel()
        laneTimer = nil
        guard let lane else { return }
        let wait = laneClock(lane.seconds)
        laneTimer = Task { [weak self] in
            try? await Task.sleep(for: wait)
            guard !Task.isCancelled else { return }
            self?.send { _ = try? await $0.laneDone(token: lane.token) }
        }
    }
}

/// A list being named: a new one, or `list` under another name.
public struct TaskListNaming: Identifiable, Equatable {
    public let list: Int64?
    public let name: String
    public var id: Int64 { list ?? 0 }

    public init(list: Int64? = nil, name: String = "") {
        self.list = list
        self.name = name
    }
}

/// Hears the core on its owner's thread and tells the model on the main
/// actor, in the order it was said.
final class TasksBridge: TasksSink, @unchecked Sendable {
    @MainActor weak var model: TasksModel?

    func page(page: TasksPageData) {
        DispatchQueue.main.async { MainActor.assumeIsolated { self.model?.heard(page: page) } }
    }

    func lane(lane: TasksLaneData?) {
        DispatchQueue.main.async { MainActor.assumeIsolated { self.model?.heard(lane: lane) } }
    }
}
