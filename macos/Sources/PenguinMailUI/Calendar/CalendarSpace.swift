import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The calendar beside the sidebar: its own two columns, the switch and the
/// calendar list at the left, and the page, which shows a day, a week, a
/// month or the agenda, at the right.
struct CalendarSpace: View {
    let model: MainModel

    var body: some View {
        NavigationSplitView {
            CalendarSidebarColumn(model: model)
                .navigationSplitViewColumnWidth(min: 160, ideal: 220, max: 300)
        } detail: {
            CalendarContent(model: model.calendar)
        }
        .toolbar { CalendarToolbar(model: model.calendar) }
        .navigationTitle(tr("Calendar"))
    }
}

/// The left column while the calendar shows. The calendar list comes in a
/// later step; until then it holds the switch and the buttons Mail's
/// sidebar has.
struct CalendarSidebarColumn: View {
    let model: MainModel

    var body: some View {
        List {}
            .safeAreaBar(edge: .top) { SpaceSwitchView(spaces: model.spaces) }
            .safeAreaBar(edge: .bottom) { SidebarFoot(model: model) }
    }
}

/// The page itself: Rust's offline line under the toolbar, then the grid.
struct CalendarContent: View {
    let model: CalendarModel

    var body: some View {
        VStack(spacing: 0) {
            if let line = model.bar?.offline {
                Text(line)
                    .font(.caption).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity).padding(.vertical, 3)
                    .background(.bar)
                    .accessibilityLabel(line)
            }
            if let page = model.page, let metrics = model.metrics {
                switch page.view {
                case .day, .week:
                    TimeGridView(
                        page: page, metrics: metrics, scroll: model.scroll,
                        open: { _ in }, openDay: { model.goTo($0); model.setView(.day) },
                        more: { _ in })
                case .month, .agenda:
                    ContentUnavailableView(tr("Calendar"), systemImage: "calendar")
                }
            } else {
                Spacer()
            }
        }
    }
}
