import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The mini month under the calendar list: its arrows, the days of the weeks
/// that hold the month, today in the accent, the week on screen banded, a dot
/// under each busy day. A click goes to that day. Rust makes every day; the
/// arrows step the mini month and leave the page where it is.
struct MiniMonthView: View {
    let mini: MiniMonthData
    let step: (Int32) -> Void
    let pick: (String) -> Void

    private let columns = Array(repeating: GridItem(.flexible(), spacing: 0), count: 7)

    /// The weekday names with ids that cannot meet the days' (numbered from
    /// 0 in the same grid): two cells with one id are one cell to SwiftUI.
    private var headings: [(id: String, name: String)] {
        mini.weekdays.enumerated().map { (id: "weekday-\($0.offset)", name: $0.element) }
    }

    var body: some View {
        VStack(spacing: 4) {
            HStack {
                Text(mini.title).font(.headline)
                Spacer()
                Button { step(-1) } label: { Image(systemName: "chevron.left") }
                    .help(mini.previous)
                    .accessibilityLabel(mini.previous)
                Button { step(1) } label: { Image(systemName: "chevron.right") }
                    .help(mini.next)
                    .accessibilityLabel(mini.next)
            }
            .buttonStyle(.borderless)
            LazyVGrid(columns: columns, spacing: 2) {
                ForEach(headings, id: \.id) { heading in
                    Text(heading.name).font(.caption2).foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
                ForEach(Array(mini.days.enumerated()), id: \.offset) { index, day in
                    MiniDayView(day: day, pick: pick, column: index % 7)
                }
            }
        }
        .padding(.horizontal, 10).padding(.vertical, 8)
    }
}

struct MiniDayView: View {
    @Environment(\.accent) private var accent
    let day: MiniDayData
    let pick: (String) -> Void
    let column: Int

    var body: some View {
        Button {
            pick(day.day)
        } label: {
            VStack(spacing: 0) {
                Text("\(day.number)")
                    .font(.caption.weight(day.today ? .bold : .regular))
                    .foregroundStyle(day.today ? Color.white : (day.inMonth ? Color.primary : Color.secondary))
                    .frame(width: 22, height: 22)
                    .background(day.today ? accent : .clear, in: Circle())
                    .overlay {
                        if day.picked && !day.today {
                            Circle().strokeBorder(accent, lineWidth: 1.5)
                        }
                    }
                Circle().fill(day.busy ? Color.secondary : .clear).frame(width: 3, height: 3)
            }
            .frame(maxWidth: .infinity)
            .background(day.inView ? accent.opacity(0.12) : .clear)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(day.spoken)
        .accessibilityAddTraits(day.picked ? [.isButton, .isSelected] : .isButton)
    }
}
