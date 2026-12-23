import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The open task: its name, day, reminder, repeat and list, the message it
/// came from, its steps and its notes.
struct TaskPane: View {
    @Bindable var tasks: TasksModel
    let task: TaskPaneData
    var narrow = false
    @State private var step = ""
    @State private var pickingDay = false
    @State private var pickingTime = false
    @FocusState private var focus: Field?

    private enum Field: Hashable { case title, step, notes }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                if narrow {
                    Button { tasks.open(nil) } label: { Image(systemName: "chevron.left") }
                        .help(tr("Back to the list")).accessibilityLabel(tr("Back to the list"))
                }
                Spacer()
                Button { tasks.delete(task.id) } label: { Image(systemName: "trash") }
                    .help(tr("Delete Task")).accessibilityLabel(tr("Delete Task"))
                if !narrow {
                    Button { tasks.open(nil) } label: { Image(systemName: "xmark") }
                        .help(tr("Close task")).accessibilityLabel(tr("Close task"))
                }
            }
            .buttonStyle(.borderless)
            .padding(.horizontal, 16).padding(.top, 14)
            Form {
                Section {
                    HStack(alignment: .firstTextBaseline, spacing: 10) {
                        TaskCircle(
                            done: task.done, color: task.color, help: task.tickHelp, name: task.tickName
                        ) { tasks.tick(task.id) }
                        TextField(tr("Task name"), text: $tasks.title, axis: .vertical)
                            .labelsHidden()
                            .textFieldStyle(.plain)
                            .font(.title3.weight(.semibold))
                            .strikethrough(task.done)
                            .focused($focus, equals: .title)
                            .onSubmit {
                                tasks.endTitle()
                                focus = nil
                            }
                    }
                }
                Section { properties }
                if let message = task.message {
                    Section(tr("From this message")) { TaskMessage(tasks: tasks, id: task.id, message: message) }
                }
                Section(tr("Steps")) { steps }
                Section(tr("Notes")) {
                    TextField(tr("Notes"), text: $tasks.notes, axis: .vertical)
                        .labelsHidden()
                        .textFieldStyle(.plain)
                        .lineLimit(3...14)
                        .focused($focus, equals: .notes)
                }
            }
            .formStyle(.grouped)
        }
        .frame(maxHeight: .infinity)
        .onChange(of: focus) { old, _ in if old == .title || old == .notes { tasks.saveText() } }
        .onChange(of: task.id) { step = "" }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(tr("Task"))
    }

    @ViewBuilder private var properties: some View {
        property(tr("Due"), "calendar", task.dueWords, late: task.late) {
            ForEach(Array(task.dueChoices.enumerated()), id: \.offset) { _, choice in
                item(choice, ask: { pickingDay = true }) { tasks.move(task.id, to: $0) }
            }
        }
        .popover(isPresented: $pickingDay) {
            TaskDayPicker(day: task.due) { day in
                pickingDay = false
                tasks.move(task.id, to: day)
            }
        }
        property(tr("Remind me"), "alarm", task.remindWords) {
            ForEach(Array(task.remindChoices.enumerated()), id: \.offset) { _, choice in
                item(choice, ask: { pickingTime = true }) { tasks.edit(.remind(at: $0)) }
            }
        }
        .popover(isPresented: $pickingTime) {
            TaskTimePicker(time: task.remind) { time in
                pickingTime = false
                tasks.edit(.remind(at: time))
            }
        }
        property(tr("Repeat"), "repeat", task.repeatWords) {
            ForEach(Array(task.repeatChoices.enumerated()), id: \.offset) { _, choice in
                item(choice, ask: {}) { tasks.edit(.repeat(every: $0)) }
            }
        }
        property(tr("List"), "list.bullet", task.listName, dot: task.color) {
            ForEach(tasks.page?.lists ?? [], id: \.filter) { list in
                if case .list(let id) = list.filter {
                    Toggle(list.label, isOn: Binding(get: { id == task.list }, set: { _ in tasks.edit(.list(id: id)) }))
                }
            }
        }
    }

    /// One of the four rows: what it is, and a menu under what it says now.
    private func property(
        _ label: String, _ symbol: String, _ value: String, dot: String? = nil, late: Bool = false,
        @ViewBuilder menu: () -> some View
    ) -> some View {
        LabeledContent {
            HStack(spacing: 6) {
                if let dot { Circle().fill(Color(hex: dot)).frame(width: 9, height: 9) }
                Menu(value) { menu() }
                    .menuStyle(.borderlessButton)
                    .fixedSize()
                    .tint(late ? .red : .primary)
                    .foregroundStyle(late ? AnyShapeStyle(.red) : AnyShapeStyle(.primary))
                    .accessibilityLabel("\(label), \(value)")
            }
        } label: {
            Label(label, systemImage: symbol)
        }
    }

    private func item(
        _ choice: TaskChoiceData, ask: @escaping () -> Void, set: @escaping (String?) -> Void
    ) -> some View {
        Toggle(
            isOn: Binding(get: { choice.checked }, set: { _ in choice.asks ? ask() : set(choice.value) })
        ) {
            Text(choice.label)
            if let hint = choice.hint { Text(hint) }
        }
    }

    @ViewBuilder private var steps: some View {
        ForEach(Array(task.steps.enumerated()), id: \.offset) { at, line in
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Toggle(
                    isOn: Binding(get: { line.done }, set: { _ in tasks.edit(.tickStep(at: UInt32(at))) })
                ) {
                    Text(line.title)
                        .strikethrough(line.done).foregroundStyle(line.done ? .secondary : .primary)
                }
                .toggleStyle(.checkbox)
                Spacer()
                Button { tasks.edit(.removeStep(at: UInt32(at))) } label: { Image(systemName: "xmark") }
                    .buttonStyle(.borderless).foregroundStyle(.secondary)
                    .help(tr("Remove step")).accessibilityLabel(line.removeName)
            }
        }
        TextField(tr("Add a step"), text: $step, prompt: Text(tr("Add a step")))
            .labelsHidden()
            .textFieldStyle(.plain)
            .focused($focus, equals: .step)
            .onSubmit {
                guard !step.trimmingCharacters(in: .whitespaces).isEmpty else { return }
                tasks.edit(.addStep(title: step))
                step = ""
                // The line keeps the cursor, for the next step.
                focus = .step
            }
    }
}

/// The message a task came from, with Reply, Open Message and the switch
/// that ticks the task when a reply goes out.
struct TaskMessage: View {
    let tasks: TasksModel
    let id: Int64
    let message: TaskMessageData

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline) {
                Text(message.from).fontWeight(.semibold).lineLimit(1)
                Spacer()
                if let date = message.date { Text(date).font(.callout).foregroundStyle(.secondary) }
            }
            Text(message.subject).lineLimit(2)
            if !message.snippet.isEmpty {
                Text(message.snippet).font(.callout).foregroundStyle(.secondary).lineLimit(2)
            }
            HStack {
                Button { tasks.openMessage(id, reply: true) } label: {
                    Label(tr("Reply"), systemImage: "arrowshape.turn.up.left")
                }
                Button(tr("Open Message")) { tasks.openMessage(id, reply: false) }
            }
            .controlSize(.small)
            .padding(.top, 4)
        }
        Toggle(
            tr("Mark done when I reply"),
            isOn: Binding(get: { message.doneOnReply }, set: { tasks.edit(.doneOnReply(on: $0)) }))
    }
}

/// A month to pick a day from.
struct TaskDayPicker: View {
    let day: String?
    let chosen: (String) -> Void
    @State private var date = Date()

    var body: some View {
        DatePicker(
            tr("Pick a date"),
            selection: Binding(get: { date }, set: { date = $0; chosen(Self.format("yyyy-MM-dd").string(from: $0)) }),
            displayedComponents: .date
        )
        .datePickerStyle(.graphical)
        .labelsHidden()
        .padding(12)
        .onAppear { if let day, let read = Self.format("yyyy-MM-dd").date(from: day) { date = read } }
    }

    static func format(_ pattern: String) -> DateFormatter {
        let format = DateFormatter()
        format.calendar = Calendar(identifier: .gregorian)
        format.locale = Locale(identifier: "en_US_POSIX")
        format.dateFormat = pattern
        return format
    }
}

/// An hour and a minute to pick a time from.
struct TaskTimePicker: View {
    let time: String?
    let chosen: (String) -> Void
    @State private var date = Date()

    var body: some View {
        VStack(alignment: .trailing, spacing: 12) {
            DatePicker(tr("Pick a time"), selection: $date, displayedComponents: .hourAndMinute)
                .datePickerStyle(.stepperField)
                .labelsHidden()
            Button(tr("Set")) { chosen(TaskDayPicker.format("HH:mm").string(from: date)) }
                .buttonStyle(.borderedProminent).seasonFilled()
                .keyboardShortcut(.defaultAction)
        }
        .padding(14)
        .onAppear { if let read = TaskDayPicker.format("HH:mm").date(from: time ?? "09:00") { date = read } }
    }
}
