import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The toolbar's Add Task, which says Task Added once the conversation has
/// one.
struct AddTaskButton: View {
    let conversation: Conversation
    let enabled: Bool

    var body: some View {
        let title = conversation.addTaskTitle
        Button {
            Task { await conversation.beginTask() }
        } label: {
            Label(title, systemImage: conversation.taskStrips.isEmpty ? "checkmark.circle" : "checkmark.circle.fill")
        }
        .disabled(!enabled)
        .help(conversation.taskStrips.isEmpty ? tr("Add a task for this message") : title)
        .accessibilityLabel(title)
    }
}

/// The open tasks made from the conversation, above its first message.
struct TaskStrips: View {
    let conversation: Conversation

    var body: some View {
        VStack(spacing: 6) {
            ForEach(conversation.taskStrips, id: \.id) { strip in
                HStack(spacing: 10) {
                    TaskCircle(done: false, color: strip.color, help: strip.tickHelp, name: strip.tickName) {
                        Task { await conversation.tickTask(strip.id) }
                    }
                    VStack(alignment: .leading, spacing: 1) {
                        Text(strip.title).fontWeight(.medium).lineLimit(1)
                        Text(strip.sub).font(.callout).foregroundStyle(.secondary).lineLimit(1)
                    }
                    Spacer(minLength: 8)
                    Button(tr("Show Task")) { conversation.showTask(strip.id) }
                        .controlSize(.small)
                }
                .padding(.horizontal, 12).padding(.vertical, 7)
                .background(Color(hex: strip.color).opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
                .accessibilityElement(children: .contain)
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 6)
    }
}

/// New Task: the name, a day with the reason for it, and the list.
struct NewTaskView: View {
    @Bindable var form: NewTaskForm
    let add: () -> Void
    let cancel: () -> Void
    @FocusState private var naming: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(tr("New Task")).font(.headline)
            caption(tr("Task"))
            TextField(tr("Task"), text: $form.title)
                .labelsHidden()
                .focused($naming)
                .onSubmit { if form.canAdd { add() } }
            caption(tr("Due"))
            Pills(spacing: 6) {
                ForEach(form.data.days, id: \.label) { choice in
                    pill(choice)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(tr("Due"))
            if let why = form.data.why {
                Text(why).font(.callout).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            caption(tr("List"))
            Picker(tr("List"), selection: $form.list) {
                if form.data.lists.isEmpty {
                    Text(tr("Tasks")).tag(Int64(0))
                }
                ForEach(form.data.lists, id: \.id) { list in
                    Text(list.name).tag(list.id)
                }
            }
            .labelsHidden()
            HStack {
                Spacer()
                Button(tr("Cancel"), action: cancel).keyboardShortcut(.cancelAction)
                Button(tr("Add Task"), action: add)
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(.borderedProminent).seasonFilled()
                    .disabled(!form.canAdd)
            }
            .padding(.top, 6)
        }
        .padding(16)
        .frame(width: 340)
        .onAppear { naming = true }
    }

    private func caption(_ words: String) -> some View {
        Text(words).font(.callout).foregroundStyle(.secondary).padding(.top, 2)
            .accessibilityHidden(true)
    }

    private func pill(_ choice: TaskDayData) -> some View {
        let on = form.day == choice.day
        return Button(choice.label) { form.day = choice.day }
            .buttonStyle(PillStyle(on: on))
            .accessibilityAddTraits(on ? .isSelected : [])
    }
}

private struct PillStyle: ButtonStyle {
    @Environment(\.accent) private var accent
    let on: Bool

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .lineLimit(1)
            .padding(.horizontal, 11).padding(.vertical, 4)
            .background(on ? AnyShapeStyle(accent.opacity(0.22)) : AnyShapeStyle(.quaternary), in: Capsule())
            .overlay(Capsule().strokeBorder(on ? accent : .clear))
            .opacity(configuration.isPressed ? 0.7 : 1)
            .contentShape(Capsule())
    }
}

/// Lays its views out in rows, as many to a row as fit.
struct Pills: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let spots = places(subviews, in: proposal.width ?? .infinity)
        return CGSize(width: spots.map(\.maxX).max() ?? 0, height: spots.map(\.maxY).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (view, spot) in zip(subviews, places(subviews, in: bounds.width)) {
            view.place(
                at: CGPoint(x: bounds.minX + spot.minX, y: bounds.minY + spot.minY),
                proposal: ProposedViewSize(spot.size))
        }
    }

    private func places(_ subviews: Subviews, in width: CGFloat) -> [CGRect] {
        var (spots, x, y, tall) = ([CGRect](), CGFloat(0), CGFloat(0), CGFloat(0))
        for view in subviews {
            let size = view.sizeThatFits(.unspecified)
            if x > 0, x + size.width > width {
                (x, y, tall) = (0, y + tall + spacing, 0)
            }
            spots.append(CGRect(origin: CGPoint(x: x, y: y), size: size))
            x += size.width + spacing
            tall = max(tall, size.height)
        }
        return spots
    }
}
