import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The calendar's sidebar: the invitations waiting for an answer, each
/// account's calendars with a check in the calendar's color, Birthdays,
/// Tasks and the hidden calendars, with the mini month and Add Calendar at the foot.
/// Rust says what each row and menu holds; this draws it and hands back what
/// the person chose.
struct CalendarSidebar: View {
    let model: MainModel

    var body: some View {
        let calendar = model.calendar
        let side = calendar.side!
        List {
            WaitingCards(side: side, cards: calendar.waiting)
            if let bar = calendar.sidebar {
                ForEach(bar.accounts, id: \.account) { account in
                    CalendarAccountSection(account: account, side: side, bar: bar)
                }
                Toggle(
                    tr("Birthdays"),
                    isOn: Binding(
                        get: { bar.birthdays }, set: { on in Task { await side.birthdays(on: on) } })
                )
                .accessibilityLabel(tr("Birthdays"))
                if bar.tasksEnabled {
                    Toggle(
                        tr("Tasks"),
                        isOn: Binding(get: { bar.tasks }, set: { on in Task { await side.tasks(on: on) } })
                    )
                    .accessibilityLabel(tr("Tasks"))
                }
                if let title = bar.hiddenTitle {
                    HiddenCalendarsMenu(title: title, hidden: bar.hidden, side: side)
                }
            }
        }
        .spaceSwitch(model.spaces)
        // The foot is tall and dense, and calendars scrolled under a soft
        // edge would show through the mini month's dates.
        .scrollEdgeEffectStyle(.hard, for: .bottom)
        .safeAreaBar(edge: .bottom) {
            VStack(spacing: 0) {
                if let bar = calendar.sidebar {
                    MiniMonthView(mini: bar.mini, step: { side.stepMonth($0) }, pick: { side.go(to: $0) })
                    Divider()
                    AddCalendarMenu(bar: bar, side: side)
                }
                SidebarFoot(model: model)
            }
        }
    }
}

struct CalendarAccountSection: View {
    let account: CalendarAccountData
    let side: CalendarSidebarModel
    let bar: CalendarSidebarData

    var body: some View {
        Section {
            if !account.folded || !account.heading {
                ForEach(account.rows, id: \.listID) { row in
                    CalendarRowView(row: row, side: side, bar: bar)
                }
                if let line = account.line {
                    Text(line).font(.caption).foregroundStyle(.secondary)
                }
                if let fix = account.fix {
                    Button(fix.title) { side.fix(account.account, fix.kind) }
                        .buttonStyle(.link)
                        .accessibilityLabel(fix.spoken)
                }
            }
        } header: {
            if account.heading { header } else { EmptyView() }
        }
    }

    private var header: some View {
        Group {
            HStack(spacing: 4) {
                Button {
                    Task { await side.fold(account, on: !account.folded) }
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: account.folded ? "chevron.right" : "chevron.down")
                            .font(.caption2)
                        Text(account.title)
                    }
                }
                .buttonStyle(.plain)
                .accessibilityLabel(account.title)
                .accessibilityHint(tr("Show or hide this account's calendars"))
                Spacer()
                if account.calendarOnly {
                    Menu {
                        Button(tr("Sign In Again…")) { side.fix(account.account, .signInAgain) }
                        Button(tr("Remove Account…")) { side.removeAccount(account.account) }
                    } label: {
                        Image(systemName: "ellipsis.circle")
                    }
                    .menuStyle(.borderlessButton).fixedSize()
                    .accessibilityLabel(fill(tr("Options for {account}"), account.address))
                }
            }
        }
    }
}

extension CalendarListRowData {
    /// A row's place in the list, apart from the cards over it.
    var listID: String { "row/\(account)/\(calendar)" }
}

struct CalendarRowView: View {
    let row: CalendarListRowData
    let side: CalendarSidebarModel
    let bar: CalendarSidebarData

    var body: some View {
        HStack(spacing: 6) {
            Toggle(
                isOn: Binding(get: { row.shown }, set: { on in Task { await side.tick(row, on: on) } })
            ) {
                Text(row.name).lineLimit(1)
            }
            .toggleStyle(.checkbox)
            Circle().fill(Color(hex: row.color)).frame(width: 8, height: 8)
                .accessibilityHidden(true)
            .accessibilityLabel(row.name)
            .accessibilityHint(row.detail)
            Spacer(minLength: 0)
            // A read that failed keeps the events and says so, quietly.
            if let problem = row.problem {
                Image(systemName: "exclamationmark.triangle").font(.caption).foregroundStyle(.secondary)
                    .help(problem)
                    .accessibilityLabel(problem)
            }
            if row.muted {
                Image(systemName: "bell.slash").font(.caption).foregroundStyle(.secondary)
                    .accessibilityLabel(row.menu.first { $0.kind == .muteReminders }?.title ?? "")
            }
        }
        .contextMenu {
            ForEach(Array(row.menu.enumerated()), id: \.offset) { _, item in
                if item.kind == .color {
                    Menu(item.title) {
                        ForEach(Array(bar.colors.enumerated()), id: \.offset) { index, color in
                            Button(color.name) { Task { await side.recolor(row, to: UInt32(index)) } }
                        }
                        Divider()
                        Button(bar.originalColor) { Task { await side.recolor(row, to: nil) } }
                    }
                } else {
                    Button(item.title) { Task { await side.choose(item, of: row) } }
                }
            }
        }
    }
}

struct HiddenCalendarsMenu: View {
    let title: String
    let hidden: [HiddenCalendarData]
    let side: CalendarSidebarModel

    var body: some View {
        Menu {
            ForEach(Array(hidden.enumerated()), id: \.offset) { _, calendar in
                Button(calendar.title) { Task { await side.unhide(calendar) } }
            }
        } label: {
            Text("\(title) \(hidden.count)")
        }
        .menuStyle(.borderlessButton)
        .accessibilityLabel(title)
        .accessibilityValue("\(hidden.count)")
    }
}

/// Add Calendar at the foot: each account's items, then a calendar link,
/// which needs no account, so the menu is always there.
struct AddCalendarMenu: View {
    let bar: CalendarSidebarData
    let side: CalendarSidebarModel

    var body: some View {
        let add = bar.add
        Menu {
            ForEach(Array(add.enumerated()), id: \.offset) { _, account in
                Section(add.count > 1 ? account.address : "") {
                    ForEach(Array(account.kinds.enumerated()), id: \.offset) { _, kind in
                        Button(Self.title(kind)) { Task { await side.add(kind, to: account) } }
                    }
                }
            }
            Section(bar.linkHeading ?? "") {
                Button(bar.linkTitle) { Task { await side.beginLink() } }
            }
        } label: {
            Label(tr("Add Calendar"), systemImage: "plus")
        }
        .menuStyle(.borderlessButton)
        .padding(.horizontal, 10).padding(.vertical, 4)
        .accessibilityLabel(tr("Add Calendar"))
    }

    static func title(_ kind: AddCalendarKind) -> String {
        switch kind {
        case .new: tr("New Calendar…")
        case .subscribe: tr("Subscribe to Calendar…")
        case .holidays: tr("Holiday Calendars…")
        }
    }
}
