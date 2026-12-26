import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Where Rust's rows and bars fall in a month. Rust says how many lines a
/// week holds and how tall it is; nothing here adds a height of its own.
enum MonthLayout {
    static func heights(_ weeks: [MonthWeekData]) -> [CGFloat] {
        weeks.map { CGFloat($0.height) }
    }

    /// The frame of a bar in its week: `first` of seven columns across, `span`
    /// columns wide, on Rust's line under the date heading.
    static func frame(
        of bar: MonthBarData, in week: MonthWeekData, width: CGFloat, metrics: CalendarMetricsData
    ) -> CGRect {
        let cell = width / 7
        return CGRect(
            x: CGFloat(bar.first) * cell + 2,
            y: CGFloat(metrics.monthHeading) + CGFloat(bar.line) * CGFloat(metrics.monthLine),
            width: CGFloat(bar.span) * cell - 4,
            height: CGFloat(metrics.monthLine) - 2)
    }
}

/// A month as Calendar.app draws it: the weekday names, then Rust's week rows.
/// A day's number opens that day; an event that runs over days is one bar
/// that carries on across the weeks; a day with more than fits says "N more".
struct MonthView: View {
    @Environment(\.accent) private var accent
    let page: CalendarPageData
    let metrics: CalendarMetricsData
    let model: CalendarModel
    let resized: (Double, Double) -> Void
    let openDay: (String) -> Void
    let open: (EventSpotData) -> Void
    let more: (MoreCardData) -> Void

    private static let names: CGFloat = 24
    static let space = "calendarMonth"

    /// The cell under `point` in the weeks' space, counted from the first.
    private func cell(at point: CGPoint, width: CGFloat) -> Int? {
        dragMonthDayAt(
            x: Double(point.x), y: Double(point.y), width: Double(width),
            weeks: page.weeks.map { Int32($0.height) }, rtl: layoutDirection == .rightToLeft
        ).map(Int.init)
    }

    @Environment(\.layoutDirection) private var layoutDirection

    var body: some View {
        GeometryReader { geometry in
            let width = geometry.size.width
            VStack(spacing: 0) {
                HStack(spacing: 0) {
                    ForEach(Array(page.days.enumerated()), id: \.offset) { _, day in
                        Text(day.weekday.uppercased())
                            .font(.caption).foregroundStyle(.secondary)
                            .frame(width: width / 7)
                            .accessibilityLabel(day.spoken)
                    }
                }
                .frame(height: Self.names)
                Divider()
                VStack(spacing: 0) {
                    ForEach(Array(page.weeks.enumerated()), id: \.offset) { _, week in
                        row(week, width: width)
                    }
                }
                .coordinateSpace(.named(Self.space))
            }
            .onChange(of: geometry.size, initial: true) {
                // Rust lays the rows out for the height under the names.
                resized(width, max(geometry.size.height - Self.names - 1, 0))
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(page.spoken)
    }

    private func row(_ week: MonthWeekData, width: CGFloat) -> some View {
        ZStack(alignment: .topLeading) {
            HStack(spacing: 0) {
                ForEach(Array(week.days.enumerated()), id: \.offset) { _, day in
                    cell(day).frame(width: width / 7)
                }
            }
            ForEach(Array(week.bars.enumerated()), id: \.offset) { _, bar in
                let frame = MonthLayout.frame(of: bar, in: week, width: width, metrics: metrics)
                MonthChip(
                    bar: bar, model: model, open: open,
                    locate: { cell(at: $0, width: width) })
                    .frame(width: frame.width, height: frame.height)
                    .offset(x: frame.minX, y: frame.minY)
            }
        }
        .frame(width: width, height: CGFloat(week.height), alignment: .topLeading)
        .overlay(alignment: .bottom) { Divider() }
    }

    private func cell(_ day: MonthDayData) -> some View {
        ZStack(alignment: .topLeading) {
            Rectangle().fill(day.shaded ? Color.gray.opacity(0.08) : .clear)
                .contentShape(Rectangle())
                .onTapGesture { Task { await model.openQuick(day: day.day) } }
                .quickPopover(model, anchoredHere: model.quickDay == day.day)
            Rectangle().fill(.quaternary).frame(width: 1).frame(maxHeight: .infinity)
                .frame(maxWidth: .infinity, alignment: .leading)
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 4) {
                    Button {
                        openDay(day.day)
                    } label: {
                        Text("\(day.number)")
                            .font(.callout.weight(day.today ? .bold : .regular))
                            .foregroundStyle(
                                day.today ? Color.white : (day.inMonth ? Color.primary : Color.secondary)
                            )
                            .padding(.horizontal, 6)
                            .background(day.today ? accent : .clear, in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(day.spoken)
                    if let place = day.place {
                        Text(place).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                    }
                    Spacer(minLength: 0)
                }
                .frame(height: CGFloat(metrics.monthHeading), alignment: .center)
                Spacer(minLength: 0)
                if let card = day.more {
                    MoreButton(card: card, action: more)
                        .frame(height: CGFloat(metrics.monthLine) - 2)
                        .padding(.horizontal, 2)
                }
            }
        }
    }
}

/// One event in a month cell, a single line: a bar tinted in the calendar's
/// color when it runs over days (square where it carries on past a week's
/// edge), a dot, the title and the start time when it does not. A task has a
/// ring to press in place of the dot.
struct MonthChip: View {
    @Environment(\.accent) private var accent
    let bar: MonthBarData
    let model: CalendarModel
    let open: (EventSpotData) -> Void
    /// The month cell under a point in the weeks' space.
    let locate: (CGPoint) -> Int?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var travel: CGSize?

    private var block: EventBlockData { bar.block }
    private var tint: Color { block.color.isEmpty ? accent : Color(hex: block.color) }
    private var struck: Bool { block.state == .declined || block.state == .canceled }

    var body: some View {
        if let task = block.task {
            TaskChip(task: task, model: model).padding(.horizontal, 2)
        } else {
            event
        }
    }

    private var event: some View {
        Button {
            open(block.spot)
        } label: {
            HStack(spacing: 4) {
                if bar.multiDay {
                    if let icon = EventBlockView.icon(block.look) { Image(systemName: icon).font(.caption2) }
                    Text(block.title).lineLimit(1).strikethrough(struck)
                    Spacer(minLength: 0)
                } else {
                    Circle()
                        .strokeBorder(tint, lineWidth: block.state == .unanswered ? 1.2 : 0)
                        .background(Circle().fill(block.state == .unanswered ? .clear : tint))
                        .frame(width: 7, height: 7)
                    Text(block.title).lineLimit(1).strikethrough(struck)
                    Spacer(minLength: 0)
                    if !block.startTime.isEmpty {
                        Text(block.startTime).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
            }
            .font(.caption)
            .padding(.horizontal, 4)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(bar.multiDay ? tint.opacity(struck ? 0.12 : 0.25) : .clear)
            .clipShape(
                UnevenRoundedRectangle(
                    topLeadingRadius: bar.startsBefore ? 0 : 4, bottomLeadingRadius: bar.startsBefore ? 0 : 4,
                    bottomTrailingRadius: bar.endsAfter ? 0 : 4, topTrailingRadius: bar.endsAfter ? 0 : 4)
            )
            .opacity(struck ? 0.7 : 1)
        }
        .buttonStyle(.plain)
        .offset(travel ?? .zero)
        .opacity(travel == nil ? 1 : 0.8)
        .zIndex(travel == nil ? 0 : 1)
        .animation(travel == nil && !reduceMotion ? .snappy(duration: 0.18) : nil, value: travel)
        .highPriorityGesture(drag, isEnabled: block.movable)
        .eventPopover(block.spot)
        .help(block.tooltip)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(block.spoken)
        .accessibilityHint(block.hint)
        .accessibilityAddTraits(.isButton)
    }

    /// A drag carries the bar to another day; Rust moves it by the days
    /// between the cell the press began in and the one it ended over.
    private var drag: some Gesture {
        DragGesture(minimumDistance: 8, coordinateSpace: .named(MonthView.space))
            .onChanged { value in
                if travel == nil { model.focus(block.spot) }
                travel = value.translation
            }
            .onEnded { value in
                defer { travel = nil }
                if model.release(block.spot, dx: Double(value.translation.width), dy: Double(value.translation.height)) {
                    return
                }
                guard let from = locate(value.startLocation), let to = locate(value.location), from != to else { return }
                let landing = dragByDays(
                    start: block.spot.start, end: block.end, allDay: block.allDay,
                    days: Int64(to - from), zone: block.zone)
                Task { await model.move(block.spot, to: landing) }
            }
    }
}
