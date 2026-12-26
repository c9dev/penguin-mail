import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// One row of the agenda or of a search's results: a dot in the calendar's
/// color, the time, the title and Rust's second line. The dot is a ring
/// while the invitation is unanswered and faded when declined. A task has a
/// ring to press.
struct AgendaRowView: View {
    @Environment(\.accent) private var accent
    let row: AgendaRowData
    let open: (EventSpotData) -> Void
    @Environment(CalendarModel.self) private var calendar: CalendarModel?

    private var tint: Color {
        row.block.color.isEmpty ? accent : Color(hex: row.block.color)
    }
    private var struck: Bool { row.block.state == .declined || row.block.state == .canceled }

    var body: some View {
        if let task = row.block.task, let calendar {
            line(task, calendar)
        } else {
            event
        }
    }

    /// A task: its ring ticks it, and the rest of the row opens it.
    private func line(_ task: TaskRingData, _ calendar: CalendarModel) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 7) {
            TaskCircle(done: false, color: task.color, help: task.tickHelp, name: task.tickName, size: 12) {
                calendar.tick(task: task.id)
            }
            Button { calendar.show(task: task.id) } label: { words }
                .buttonStyle(.plain)
                .accessibilityLabel(row.block.spoken)
        }
        .padding(.vertical, 4).padding(.horizontal, 12)
        .accessibilityElement(children: .contain)
    }

    private var words: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(row.when)
                .font(.callout).foregroundStyle(.secondary)
                .frame(width: 96, alignment: .leading)
            VStack(alignment: .leading, spacing: 1) {
                Text(row.block.title)
                    .strikethrough(struck)
                    .foregroundStyle(struck ? .secondary : .primary)
                if !row.subtitle.isEmpty {
                    Text(row.subtitle).font(.caption).foregroundStyle(.secondary)
                }
            }
            Spacer(minLength: 0)
        }
        .contentShape(Rectangle())
    }

    private var event: some View {
        Button {
            open(row.block.spot)
        } label: {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Circle()
                    .strokeBorder(tint, lineWidth: row.block.state == .unanswered ? 1.5 : 0)
                    .background(Circle().fill(row.block.state == .unanswered ? .clear : tint))
                    .frame(width: 9, height: 9)
                    .opacity(struck ? 0.4 : 1)
                words
            }
            .padding(.vertical, 4).padding(.horizontal, 12)
        }
        .buttonStyle(.plain)
        .eventPopover(row.block.spot)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.block.spoken)
        .accessibilityHint(row.block.hint)
        .accessibilityAddTraits(.isButton)
    }
}

/// A list of days with a heading each, shared by the agenda and the results.
struct DayList: View {
    let days: [AgendaDayData]
    let open: (EventSpotData) -> Void

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 0, pinnedViews: [.sectionHeaders]) {
            ForEach(days, id: \.day) { day in
                Section {
                    // A day's rows are few: drawn together, they come out whole
                    // when the list is drawn off screen, too.
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(day.rows.enumerated()), id: \.offset) { _, row in
                            AgendaRowView(row: row, open: open)
                        }
                    }
                } header: {
                    Text(day.heading)
                        .font(.headline)
                        .padding(.horizontal, 12).padding(.vertical, 4)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(.bar)
                        .accessibilityAddTraits(.isHeader)
                }
                .id(day.day)
            }
        }
    }
}

/// The agenda: the days from Rust, asking for later days near the end and
/// earlier ones at the top, and saying when nothing earlier is held.
struct AgendaView: View {
    let model: CalendarModel
    let open: (EventSpotData) -> Void

    var body: some View {
        VStack(spacing: 0) {
            if let line = model.bar?.older {
                HStack(spacing: 6) {
                    if model.bar?.olderBusy == true { ProgressView().controlSize(.small) }
                    Text(line).font(.caption).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity).padding(.vertical, 4)
                .accessibilityElement(children: .combine)
            }
            ScrollViewReader { reader in
                ScrollView {
                    VStack(spacing: 0) {
                        Color.clear.frame(height: 1)
                            .onAppear { model.nearStart() }
                        if model.noEarlier {
                            Text(AgendaWords.noEarlier)
                                .font(.caption).foregroundStyle(.secondary)
                                .padding(8)
                        }
                        DayList(days: model.agenda, open: open)
                    }
                }
                // `onAppear` on a row at the end fires once, when the list
                // comes on screen, so the scroll itself says where it is. The
                // height is part of the end's answer: days that arrive and
                // still leave the end in sight ask for the next ones.
                .onScrollGeometryChange(for: AgendaEnd.self) { AgendaEnd($0) } action: { _, end in
                    if end.near { model.nearEnd() }
                }
                .onScrollGeometryChange(for: Bool.self) {
                    $0.contentOffset.y + $0.contentInsets.top < AgendaEnd.reach
                } action: { _, atTop in
                    if atTop { model.nearStart() }
                }
                .onChange(of: model.agendaStarts) {
                    if let first = model.agenda.first { reader.scrollTo(first.day, anchor: .top) }
                }
                .onChange(of: model.agendaKept) {
                    if let kept = model.agendaKept { reader.scrollTo(kept.day, anchor: .top) }
                }
            }
        }
    }
}

/// Whether the end of the agenda is in reach, and how tall the list was then.
struct AgendaEnd: Equatable {
    /// How close to an end, in points, asks for more days.
    static let reach: CGFloat = 200
    let near: Bool
    let height: CGFloat

    init(_ scroll: ScrollGeometry) {
        height = scroll.contentSize.height
        near = height - scroll.visibleRect.maxY < Self.reach
    }
}

enum AgendaWords {
    /// Rust's line, in the words the table has for it.
    static var noEarlier: String { tr("Nothing earlier on this computer") }
}
