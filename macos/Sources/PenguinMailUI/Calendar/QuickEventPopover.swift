import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Quick create's popover: the time line, a title with the cursor in it, the
/// type switch where the calendar takes more than events, the calendar it
/// goes on, and Return to save. Rust words the lines and says what each
/// calendar takes; this draws them.
struct QuickEventPopover: View {
    @Environment(\.accent) private var accent
    @Bindable var quick: QuickEventModel
    @FocusState private var titleFocused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(quick.when).font(.caption).foregroundStyle(.secondary)
            TextField(quick.data.placeholder, text: $quick.title)
                .textFieldStyle(.roundedBorder)
                .focused($titleFocused)
                .onSubmit { Task { await quick.save() } }
                .accessibilityLabel(quick.data.placeholder)
            if !quick.types.isEmpty {
                Picker(
                    "",
                    selection: Binding(
                        get: { quick.kind }, set: { new in Task { await quick.pick(kind: new) } })
                ) {
                    ForEach(quick.types, id: \.kind) { type in
                        Text(type.title).tag(type.kind)
                    }
                }
                .pickerStyle(.segmented).labelsHidden()
            }
            calendarMenu
            HStack {
                Button(tr("More Details")) { Task { await quick.moreDetails() } }
                Spacer()
                Button(tr("Save")) { Task { await quick.save() } }
                    .keyboardShortcut(.defaultAction).seasonFilled()
                    .disabled(!quick.canSave)
            }
        }
        .padding(12)
        .frame(width: 280)
        .onAppear { titleFocused = true }
        .onExitCommand { quick.close() }
    }

    private var calendarMenu: some View {
        let current = quick.calendars[quick.picked]
        return Menu {
            ForEach(Array(quick.calendars.enumerated()), id: \.offset) { index, calendar in
                Button {
                    Task { await quick.pick(calendar: index) }
                } label: {
                    HStack {
                        if index == quick.picked { Image(systemName: "checkmark") }
                        Text(calendar.account.map { "\(calendar.name), \($0)" } ?? calendar.name)
                    }
                }
                .accessibilityLabel(calendar.spoken)
            }
        } label: {
            HStack(spacing: 6) {
                Circle().fill(current.color.isEmpty ? accent : Color(hex: current.color))
                    .frame(width: 9, height: 9)
                VStack(alignment: .leading, spacing: 0) {
                    Text(current.name)
                    if let account = current.account {
                        Text(account).font(.caption2).foregroundStyle(.secondary)
                    }
                }
            }
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .disabled(quick.calendars.count < 2)
        .accessibilityLabel(quickCalendarLabel(name: current.spoken))
    }
}

extension View {
    /// Hangs quick create's popover from this view while it is open and
    /// `anchoredHere` says this is the view it points at.
    func quickPopover(_ model: CalendarModel, anchoredHere: Bool) -> some View {
        popover(
            isPresented: Binding(
                get: { anchoredHere && model.quick != nil },
                set: { if !$0 { model.closeQuick() } }),
            arrowEdge: .trailing
        ) {
            if let quick = model.quick { QuickEventPopover(quick: quick) }
        }
    }
}
