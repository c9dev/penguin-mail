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
        // Beside the arrows, not centered: a centered title leaves each side
        // of the bar half the width, and the search field folds into a
        // button there is room for.
        ToolbarItem(placement: .navigation) {
            if let bar = model.bar {
                HStack(spacing: 4) {
                    Text(bar.title).font(.title3.bold())
                    Text(bar.titleRest).font(.title3).foregroundStyle(.secondary)
                    if !bar.week.isEmpty {
                        Text(bar.week).font(.caption).foregroundStyle(.secondary)
                    }
                }
                // The bar draws its capsule tight around the text, and the
                // last letter touched the edge.
                .padding(.horizontal, 8)
                .accessibilityElement(children: .combine)
            }
        }
        ToolbarItem(placement: .primaryAction) {
            // Refresh turns into a spinner until Rust says the pass ended.
            if model.refreshing {
                ProgressView().controlSize(.small)
                    .accessibilityLabel(tr("Refresh"))
            } else {
                Button {
                    Task { await model.refresh() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .help(tr("Refresh"))
                .accessibilityLabel(tr("Refresh"))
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
            let types = model.bar?.newEvent.types ?? []
            if types.count > 1 {
                // A menu of the types the calendars take, as the split button's.
                Menu {
                    ForEach(types, id: \.kind) { type in
                        Button(type.title) { Task { await model.newEvent(type.kind) } }
                    }
                } label: {
                    Label(tr("New Event"), systemImage: "plus")
                } primaryAction: {
                    Task { await model.newEvent() }
                }
                .disabled(!look.enabled)
                .help(look.help)
                .accessibilityLabel(tr("New Event"))
                // GTK's words for the split button's arrow say what the
                // menu holds.
                .accessibilityHint(tr("New Focus Time or Out of Office"))
            } else {
                Button {
                    Task { await model.newEvent() }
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
}
