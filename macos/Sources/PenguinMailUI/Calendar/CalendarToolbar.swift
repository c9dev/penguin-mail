import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What New Event says and whether it can go: off, with Rust's reason as its
/// help, while no calendar takes new events.
struct NewEventLook: Equatable {
    let enabled: Bool
    let help: String

    init(_ data: NewEventData?) {
        enabled = data?.enabled ?? false
        help = data?.name ?? ""
    }
}

/// The calendar's toolbar: Today and the two arrows Rust names, the title
/// with the month bold and the year and week beside it, the view picker
/// with Rust's choices, and New Event.
struct CalendarToolbar: ToolbarContent {
    let model: CalendarModel

    var body: some ToolbarContent {
        ToolbarItemGroup(placement: .navigation) {
            Button(tr("Today")) { model.today() }
                .help(tr("Go to today"))
            Button {
                model.step(-1)
            } label: {
                Image(systemName: "chevron.left")
            }
            .help(model.bar?.previous ?? "")
            .accessibilityLabel(model.bar?.previous ?? "")
            Button {
                model.step(1)
            } label: {
                Image(systemName: "chevron.right")
            }
            .help(model.bar?.next ?? "")
            .accessibilityLabel(model.bar?.next ?? "")
        }
        ToolbarItem(placement: .principal) {
            if let bar = model.bar {
                HStack(spacing: 4) {
                    Text(bar.title).font(.title3.bold())
                    Text(bar.titleRest).font(.title3).foregroundStyle(.secondary)
                    if !bar.week.isEmpty {
                        Text(bar.week).font(.caption).foregroundStyle(.secondary)
                    }
                }
                .accessibilityElement(children: .combine)
            }
        }
        ToolbarItem(placement: .primaryAction) {
            if let bar = model.bar {
                Picker(
                    "",
                    selection: Binding(get: { bar.view }, set: { model.setView($0) })
                ) {
                    ForEach(bar.views, id: \.view) { choice in
                        Text(choice.title).tag(choice.view)
                    }
                }
                .pickerStyle(.segmented)
                .accessibilityLabel(tr("View"))
            }
        }
        ToolbarItem(placement: .primaryAction) {
            let look = NewEventLook(model.bar?.newEvent)
            Button {
                model.run(.newEvent)
            } label: {
                Label(tr("New Event"), systemImage: "plus")
            }
            .disabled(!look.enabled)
            .help(look.help)
            .accessibilityLabel(tr("New Event"))
            .accessibilityHint(look.enabled ? "" : look.help)
        }
    }
}
