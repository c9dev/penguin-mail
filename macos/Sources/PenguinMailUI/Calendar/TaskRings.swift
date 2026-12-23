import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The Tasks row over the all-day events of a day or a week: each day's open
/// tasks as a ring and a name, and "N more" where they do not all fit. Rust
/// says how many that is.
struct TaskLaneView: View {
    let days: [TaskLaneDayData]
    let columnWidth: CGFloat
    let model: CalendarModel

    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            ForEach(Array(days.enumerated()), id: \.offset) { _, day in
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(day.shown, id: \.id) { TaskChip(task: $0, model: model) }
                    if let words = day.more {
                        MoreTasks(words: words, tasks: day.rest, model: model)
                    }
                }
                .padding(.horizontal, 3)
                .frame(width: columnWidth, alignment: .leading)
            }
        }
        .padding(.vertical, 3)
    }
}

/// A ring that ticks the task and a name that opens it.
struct TaskChip: View {
    let task: TaskRingData
    let model: CalendarModel

    var body: some View {
        HStack(spacing: 4) {
            TaskCircle(done: false, color: task.color, help: task.tickHelp, name: task.tickName, size: 12) {
                model.tick(task: task.id)
            }
            Button { model.show(task: task.id) } label: {
                Text(task.title).font(.caption).lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(task.title)
        }
        .frame(height: 17)
        .accessibilityElement(children: .contain)
    }
}

private struct MoreTasks: View {
    let words: String
    let tasks: [TaskRingData]
    let model: CalendarModel
    @State private var shown = false

    var body: some View {
        Button(words) { shown = true }
            .buttonStyle(.plain)
            .font(.caption2.weight(.medium)).foregroundStyle(.secondary)
            .popover(isPresented: $shown) {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(tasks, id: \.id) { TaskChip(task: $0, model: model) }
                }
                .padding(12)
                .frame(width: 260)
            }
    }
}
