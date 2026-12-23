import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The calendar beside the sidebar: its own two columns, the switch and the
/// calendar list at the left, and the page, which shows a day, a week, a
/// month or the agenda, at the right.
struct CalendarSpace: View {
    let model: MainModel
    @Binding var searchShown: Bool

    var body: some View {
        NavigationSplitView {
            CalendarSidebarColumn(model: model)
                .navigationSplitViewColumnWidth(min: 240, ideal: 250, max: 320)
        } detail: {
            CalendarContent(model: model.calendar)
                // On the detail column, where the room is: on the split view
                // the system sets the items in the strip above the sidebar,
                // and New Event ends up behind the double arrow.
                .lateToolbar { CalendarToolbar(model: model.calendar) }
        }
        .calendarSheets(model.calendar.side)
        .eventEditor(model.calendar)
        .sheet(isPresented: Bindable(model.calendar).dateAsked) {
            GoToDateSheet(model: model.calendar)
        }
        // Command-F, which Rust names, puts the cursor in the field.
        .onChange(of: model.calendar.searchRequested) { searchShown = true }
        .onChange(of: searchShown) {
            if !searchShown, model.calendar.searching { model.calendar.endSearch() }
        }
        // The window keeps its title, which the Window menu and Mission
        // Control read. Drawn in the toolbar it takes 140 points the search
        // field needs, and the switch above the sidebar already says where
        // you are.
        .navigationTitle(tr("Calendar"))
        .toolbar(removing: .title)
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
            } else if let empty = model.bar?.empty {
                CalendarEmptyPage(empty: empty, model: model)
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

/// What stands in for the grid while no account reaches a calendar: Rust's
/// title and words, Connect for each Gmail account whose calendar waits,
/// then a calendar link and a calendar account.
struct CalendarEmptyPage: View {
    let empty: CalendarEmptyData
    let model: CalendarModel

    var body: some View {
        ContentUnavailableView {
            Label(empty.title, systemImage: "calendar")
        } description: {
            Text(empty.body)
        } actions: {
            VStack(spacing: 12) {
                ForEach(empty.connect, id: \.account) { offer in
                    Button(offer.title) { model.side.fix(offer.account, .connect) }
                        .buttonStyle(.borderedProminent).seasonFilled()
                }
                if empty.linkSuggested {
                    Button(empty.link, action: link).buttonStyle(.borderedProminent).seasonFilled()
                } else {
                    Button(empty.link, action: link).buttonStyle(.bordered)
                }
                Button(empty.add) { model.addCalendarAccount() }
                    .buttonStyle(.bordered)
            }
            .controlSize(.large)
        }
    }

    private func link() {
        Task { await model.side.beginLink() }
    }
}
