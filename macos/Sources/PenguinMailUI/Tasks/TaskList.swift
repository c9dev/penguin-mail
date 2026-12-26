import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The tasks of the view on screen: its title and date, the entry, then the
/// rows under their headings, or why there are none.
struct TaskList: View {
    let tasks: TasksModel
    var narrow = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var focus: Place?

    enum Place: Hashable { case entry, rows }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let page = tasks.page {
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(page.title).font(.largeTitle.bold()).lineLimit(1)
                            .accessibilityAddTraits(.isHeader)
                        Text(narrow ? page.shortSub : page.sub).foregroundStyle(.secondary).lineLimit(1)
                    }
                    Spacer()
                    TasksMore(tasks: tasks).padding(.top, 8)
                }
                .padding(.horizontal, 24).padding(.top, 16).padding(.bottom, 12)
                if page.takesEntry {
                    TaskEntry(tasks: tasks)
                        .focused($focus, equals: .entry)
                        .onExitCommand { tasks.escape(inEntry: true) }
                        .padding(.horizontal, 20).padding(.bottom, 8)
                }
                if let empty = page.empty {
                    nothing(empty)
                } else {
                    rows(page)
                }
            } else {
                Spacer()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onChange(of: tasks.entryWanted, initial: true) {
            guard tasks.entryWanted else { return }
            tasks.entryWanted = false
            // The entry may be on its way in, where it cannot take the
            // cursor yet.
            Task { focus = .entry }
        }
    }

    private func rows(_ page: TasksPageData) -> some View {
        List(
            selection: Binding(get: { page.open?.id }, set: { tasks.open($0) })
        ) {
            ForEach(TaskGroup.of(page.rows)) { group in
                Section {
                    ForEach(group.rows, id: \.id) { row in
                        TaskRow(tasks: tasks, row: row).tag(row.id)
                    }
                } header: {
                    if let heading = group.heading { header(heading) }
                }
            }
        }
        .listStyle(.inset)
        .focused($focus, equals: .rows)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.2), value: page.rows.map(\.id))
        .onKeyPress(.space) {
            guard let id = page.open?.id else { return .ignored }
            tasks.tick(id)
            return .handled
        }
        .onDeleteCommand { if let id = page.open?.id { tasks.delete(id) } }
    }

    private func header(_ heading: TaskHeadingData) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(heading.label).font(.headline)
                .foregroundStyle(heading.overdue ? AnyShapeStyle(.red) : AnyShapeStyle(.primary))
            if let sub = heading.sub { Text(sub).foregroundStyle(.secondary) }
            Spacer()
            if heading.overdue {
                Button(tr("Move to Today")) { tasks.overdueToToday() }.buttonStyle(.link)
            }
        }
    }

    private func nothing(_ empty: TasksEmptyData) -> some View {
        ContentUnavailableView {
            Label(empty.title, systemImage: "checkmark.circle")
        } description: {
            Text(empty.body)
        } actions: {
            if empty.upcoming {
                Button(tr("Show Upcoming")) { tasks.show(.upcoming) }
            }
        }
    }
}

/// The rows from one heading to the next.
struct TaskGroup: Identifiable {
    let id: Int
    let heading: TaskHeadingData?
    var rows: [TaskRowData]

    static func of(_ rows: [TaskRowData]) -> [TaskGroup] {
        var groups: [TaskGroup] = []
        for row in rows {
            if groups.isEmpty || row.heading != nil {
                groups.append(TaskGroup(id: groups.count, heading: row.heading, rows: [row]))
            } else {
                groups[groups.count - 1].rows.append(row)
            }
        }
        return groups
    }
}

/// The line a task is typed in, with what Rust read of it below.
struct TaskEntry: View {
    @Bindable var tasks: TasksModel

    var body: some View {
        let typed = !tasks.entry.trimmingCharacters(in: .whitespaces).isEmpty
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                Image(systemName: "plus").foregroundStyle(.secondary)
                TextField(
                    tr("Add a task"), text: $tasks.entry,
                    prompt: Text(tr("Add a task, such as “Call the bank Friday 10:00 #work”"))
                )
                .textFieldStyle(.plain)
                .accessibilityLabel(tr("Add a task"))
                .onSubmit { tasks.add() }
                if typed {
                    Button(tr("Add")) { tasks.add() }
                        .buttonStyle(.borderedProminent).seasonFilled().controlSize(.small)
                }
            }
            if typed, !tasks.chips.isEmpty {
                HStack(spacing: 6) {
                    ForEach(Array(tasks.chips.enumerated()), id: \.offset) { _, chip in
                        TaskMark(mark: chip)
                            .font(.callout)
                            .padding(.horizontal, 8).padding(.vertical, 3)
                            .background(.quaternary, in: Capsule())
                    }
                }
                .accessibilityElement(children: .combine)
                .accessibilityLabel(tr("What was read"))
                .accessibilityValue(tasks.chips.map(\.text).joined(separator: ", "))
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 9)
        .background(.quinary, in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.separator))
    }
}

/// A small icon, or a list's dot, with its words.
struct TaskMark: View {
    let mark: TaskMarkData

    var body: some View {
        HStack(spacing: 5) {
            if let color = mark.color {
                Circle().fill(Color(hex: color)).frame(width: 8, height: 8)
            } else {
                Image(systemName: Self.symbol(mark.kind)).imageScale(.small)
            }
            Text(mark.text).lineLimit(1)
        }
    }

    static func symbol(_ kind: TaskMarkKind) -> String {
        switch kind {
        case .mail: "envelope"
        case .list: "circle.fill"
        case .reminder: "alarm"
        case .repeat: "repeat"
        case .steps: "checklist"
        case .due: "calendar"
        }
    }
}

/// The round tick, in the color of the task's list.
struct TaskCircle: View {
    let done: Bool
    let color: String
    let help: String
    let name: String
    var size: CGFloat = 20
    let press: () -> Void

    var body: some View {
        Button(action: press) {
            Image(systemName: done ? "checkmark.circle.fill" : "circle")
                .font(.system(size: size, weight: .light))
                .foregroundStyle(Color(hex: color))
                .contentTransition(.symbolEffect(.replace))
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .help(help)
        .accessibilityLabel(name)
        .accessibilityAddTraits(done ? .isSelected : [])
    }
}

struct TaskRow: View {
    let tasks: TasksModel
    let row: TaskRowData
    @State private var over = false
    @State private var picking = false

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            TaskCircle(done: row.done, color: row.color, help: row.tickHelp, name: row.tickName) {
                tasks.tick(row.id)
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(row.title).lineLimit(1)
                    .strikethrough(row.done).foregroundStyle(row.done ? .secondary : .primary)
                if !row.marks.isEmpty {
                    HStack(spacing: 12) {
                        ForEach(Array(row.marks.enumerated()), id: \.offset) { _, mark in
                            TaskMark(mark: mark)
                        }
                    }
                    .font(.callout).foregroundStyle(.secondary)
                }
            }
            Spacer(minLength: 8)
            if (over || picking) && !row.done {
                quick
            } else if !row.when.isEmpty {
                Text(row.when).font(.callout)
                    .foregroundStyle(row.late ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
            }
        }
        .padding(.vertical, 5)
        .opacity(row.leaving ? 0.5 : 1)
        .contentShape(Rectangle())
        .onHover { over = $0 }
        .contextMenu { menu }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(row.spoken)
        .accessibilityAction(named: row.tickHelp) { tasks.tick(row.id) }
    }

    private var quick: some View {
        HStack(spacing: 10) {
            if row.canWait {
                Button { tasks.moveToTomorrow(row.id) } label: { Image(systemName: "arrow.right") }
                    .help(tr("Move to Tomorrow"))
                    .accessibilityLabel(fill(tr("Move to tomorrow: {title}"), ["title": row.title]))
            }
            Button { picking = true } label: { Image(systemName: "calendar") }
                .help(tr("Change Date"))
                .accessibilityLabel(fill(tr("Change date: {title}"), ["title": row.title]))
                .popover(isPresented: $picking) {
                    TaskDayPicker(day: row.due) { day in
                        picking = false
                        tasks.move(row.id, to: day)
                    }
                }
        }
        .buttonStyle(.borderless)
    }

    @ViewBuilder private var menu: some View {
        Button(row.tickHelp) { tasks.tick(row.id) }
        if row.canWait { Button(tr("Move to Tomorrow")) { tasks.moveToTomorrow(row.id) } }
        if !row.done { Button(tr("Change Date")) { picking = true } }
        Divider()
        Button(tr("Delete Task"), role: .destructive) { tasks.delete(row.id) }
    }
}
