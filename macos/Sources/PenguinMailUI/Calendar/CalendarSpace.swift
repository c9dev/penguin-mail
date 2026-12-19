import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The calendar beside the sidebar: its own two columns, the switch and the
/// calendar list at the left, and the page, which shows a day, a week, a
/// month or the agenda, at the right.
struct CalendarSpace: View {
    let model: MainModel
    @State private var searchShown = false

    var body: some View {
        NavigationSplitView {
            CalendarSidebarColumn(model: model)
                .navigationSplitViewColumnWidth(min: 160, ideal: 220, max: 300)
        } detail: {
            CalendarContent(model: model.calendar)
        }
        .toolbar { CalendarToolbar(model: model.calendar) }
        .calendarSheets(model.calendar.side)
        .eventEditor(model.calendar)
        .sheet(isPresented: Bindable(model.calendar).dateAsked) {
            GoToDateSheet(model: model.calendar)
        }
        .sheet(item: Bindable(model.accountSheets).removing) { sheet in
            AccountRemovalSheet(sheets: model.accountSheets, sheet: sheet)
        }
        .searchable(
            text: Binding(
                get: { model.calendar.searchText },
                set: { model.calendar.search($0) }),
            isPresented: $searchShown,
            placement: .toolbar, prompt: Text(tr("Search the Calendar"))
        )
        // Command-F, which Rust names, puts the cursor in the field.
        .onChange(of: model.calendar.searchRequested) { searchShown = true }
        .onChange(of: searchShown) {
            if !searchShown, model.calendar.searching { model.calendar.endSearch() }
        }
        .navigationTitle(tr("Calendar"))
    }
}

/// The left column while the calendar shows: the switch, the invitations
/// waiting, the calendars of each account, the mini month and Add Calendar.
struct CalendarSidebarColumn: View {
    let model: MainModel

    var body: some View {
        CalendarSidebar(model: model)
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
            if model.searching {
                CalendarResults(model: model)
            } else if let page = model.page, let metrics = model.metrics {
                switch page.view {
                case .day, .week:
                    TimeGridView(
                        page: page, metrics: metrics, scroll: model.scroll, model: model,
                        open: { spot in
                            model.focus(spot)
                            Task { await model.show(spot) }
                        }, openDay: { model.openDay($0) },
                        more: { card in Task { await model.showMore(card) } })
                case .month:
                    MonthView(
                        page: page, metrics: metrics, model: model,
                        resized: { model.resized(width: $0, height: $1) },
                        openDay: { model.openDay($0) }, open: { spot in Task { await model.show(spot) } },
                        more: { card in Task { await model.showMore(card) } })
                case .agenda:
                    AgendaView(model: model, open: { spot in Task { await model.show(spot) } })
                }
            } else {
                Spacer()
            }
        }
        .environment(model)
    }
}
