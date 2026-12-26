import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The left column while Tasks shows: the views, the lists with their
/// colors, and New List.
struct TasksSidebar: View {
    let model: MainModel

    var body: some View {
        TaskLists(tasks: model.tasks)
            .spaceSwitch(model.spaces)
            .safeAreaBar(edge: .bottom) { SidebarFoot(model: model) }
    }
}

struct TaskLists: View {
    let tasks: TasksModel
    @Environment(\.accent) private var accent

    var body: some View {
        List(
            selection: Binding(
                get: { tasks.page?.filter },
                set: { if let filter = $0, filter != tasks.page?.filter { tasks.show(filter) } })
        ) {
            if let page = tasks.page {
                Section {
                    ForEach(page.views, id: \.filter) { view in
                        line(view) {
                            Image(systemName: Self.symbol(view.filter)).foregroundStyle(accent)
                        }
                    }
                }
                Section(tr("Lists")) {
                    ForEach(page.lists, id: \.filter) { list in
                        line(list) {
                            Circle().fill(Color(hex: list.color ?? "")).frame(width: 10, height: 10)
                        }
                        .contextMenu {
                            if case .list(let id) = list.filter {
                                TaskListMenu(tasks: tasks, id: id, list: list)
                            }
                        }
                    }
                    Button { tasks.naming = TaskListNaming() } label: {
                        Label(tr("New List"), systemImage: "plus").foregroundStyle(.secondary)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .listStyle(.sidebar)
    }

    private func line(_ nav: TaskNavData, @ViewBuilder icon: () -> some View) -> some View {
        HStack(spacing: 8) {
            icon().frame(width: 20)
            Text(nav.label).lineLimit(1)
            Spacer()
            if nav.count > 0 {
                Text("\(nav.count)").foregroundStyle(.secondary).monospacedDigit()
            }
        }
        .tag(nav.filter)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(nav.spoken)
    }

    static func symbol(_ filter: TaskFilterKind) -> String {
        switch filter {
        case .today: "star"
        case .upcoming: "calendar"
        case .all: "list.bullet"
        case .fromMail: "envelope"
        case .done: "checkmark.circle"
        case .list: "circle.fill"
        }
    }
}

/// Rename, Color and Delete for one list.
struct TaskListMenu: View {
    let tasks: TasksModel
    let id: Int64
    let list: TaskNavData

    var body: some View {
        Button(tr("Rename List")) { tasks.naming = TaskListNaming(list: id, name: list.label) }
        Picker(
            tr("Change Color"),
            selection: Binding(get: { Int(list.hue ?? 0) }, set: { tasks.color(id, $0) })
        ) {
            ForEach(Array(tasks.colors.enumerated()), id: \.offset) { hue, color in
                Label {
                    Text(color.name)
                } icon: {
                    Image(systemName: "circle.fill").foregroundStyle(Color(hex: color.color), .clear)
                }
                .tag(hue)
            }
        }
        .pickerStyle(.menu)
        Button(tr("Delete List"), role: .destructive) { tasks.delete(list: id) }
    }
}
