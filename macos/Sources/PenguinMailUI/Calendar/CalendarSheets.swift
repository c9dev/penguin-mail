import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The sheet of New Calendar, Rename, Subscribe and Subscribe to Calendar
/// Link: Rust's heading and words over a field, with swatches for the color
/// of a new calendar and a name for a link.
struct CalendarSheetView: View {
    let side: CalendarSidebarModel
    @Bindable var state: CalendarSheetState

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(state.data.heading).font(.headline)
            if let body = state.data.body {
                Text(body).font(.callout).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            TextField(prompt, text: $state.text)
                .textFieldStyle(.roundedBorder)
                .accessibilityLabel(fieldName)
                .onSubmit { save() }
                .onChange(of: state.text) { side.typed(state) }
            if case .link = state.kind {
                TextField(tr("Name (optional)"), text: $state.name)
                    .textFieldStyle(.roundedBorder)
                    .accessibilityLabel(tr("Calendar name"))
                    .onSubmit { save() }
            }
            if case .new = state.kind {
                HStack(spacing: 8) {
                    ForEach(Array(side.colors.enumerated()), id: \.offset) { index, color in
                        Button {
                            state.color = UInt32(index)
                        } label: {
                            Circle().fill(Color(hex: color.hex)).frame(width: 18, height: 18)
                                .overlay {
                                    if state.color == UInt32(index) {
                                        Circle().strokeBorder(Color.primary, lineWidth: 2)
                                    }
                                }
                        }
                        .buttonStyle(.plain)
                        .help(color.name)
                        .accessibilityLabel(color.name)
                        .accessibilityAddTraits(state.color == UInt32(index) ? .isSelected : [])
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel(tr("Color"))
            }
            HStack {
                Spacer()
                Button(tr("Cancel")) { side.cancelSheet() }
                    .keyboardShortcut(.cancelAction)
                Button(verb, action: save)
                    .keyboardShortcut(.defaultAction).seasonFilled()
                    .disabled(!state.canSave)
            }
        }
        .padding(20)
        .frame(width: 380)
    }

    private var prompt: String {
        switch state.kind {
        case .new: tr("Name")
        case .rename: ""
        case .subscribe, .link: "https://example.com/calendar.ics"
        }
    }

    private var fieldName: String {
        switch state.kind {
        case .subscribe: return tr("Calendar address")
        case .link: return tr("Calendar link")
        default: return tr("Calendar name")
        }
    }

    private var verb: String {
        switch state.kind {
        case .new: tr("Create")
        case .rename: tr("Rename")
        case .subscribe, .link: tr("Subscribe")
        }
    }

    private func save() {
        Task { await side.save(state) }
    }
}

/// The Holiday Calendars sheet: a switch for each region.
struct HolidaysSheet: View {
    let side: CalendarSidebarModel
    let state: HolidaysState

    var body: some View {
        VStack(spacing: 0) {
            Text(tr("Holiday Calendars")).font(.headline).padding(.top, 16)
            Text(state.body).font(.callout).foregroundStyle(.secondary)
                .padding(.horizontal, 20).padding(.vertical, 8)
            List {
                ForEach(Array(state.regions.enumerated()), id: \.offset) { _, region in
                    Toggle(
                        region.title,
                        isOn: Binding(
                            get: { region.added },
                            set: { on in Task { await side.setHoliday(region, on: on) } })
                    )
                    .disabled(state.working.contains(region.id))
                    .accessibilityLabel(region.spoken)
                }
            }
            HStack {
                Spacer()
                Button(tr("Done")) { side.closeHolidays() }
                    .keyboardShortcut(.defaultAction).seasonFilled()
            }
            .padding(12)
        }
        .frame(width: 420, height: 560)
    }
}

extension View {
    /// The sheets and the questions the calendar sidebar opens.
    func calendarSheets(_ side: CalendarSidebarModel) -> some View {
        @Bindable var side = side
        return self
            .sheet(item: $side.sheet) { state in CalendarSheetView(side: side, state: state) }
            .sheet(item: $side.holidays) { state in HolidaysSheet(side: side, state: state) }
            .alert(
                side.ask?.data.heading ?? "",
                isPresented: Binding(get: { side.ask != nil }, set: { if !$0 { side.cancelAsk() } }),
                presenting: side.ask
            ) { state in
                Button(state.data.verb, role: state.data.destructive ? .destructive : nil) {
                    Task { await side.confirm(state) }
                }
                Button(tr("Cancel"), role: .cancel) { side.cancelAsk() }
            } message: { state in
                Text(state.data.body)
            }
    }
}
