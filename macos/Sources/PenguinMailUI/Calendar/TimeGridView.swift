import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// A day or a week as Calendar.app draws it: the day headings with the
/// working place under each, the Tasks row, the all-day strip, the hour gutter, the
/// columns with the hours outside work shaded, the blocks in their lanes
/// and the red line at now. Rust placed every block; this draws them where
/// it said.
struct TimeGridView: View {
    @Environment(\.accent) private var accent
    let page: CalendarPageData
    let metrics: CalendarMetricsData
    let scroll: CalendarModel.ScrollRequest?
    let model: CalendarModel
    let open: (EventSpotData) -> Void
    let openDay: (String) -> Void
    let more: (MoreCardData) -> Void

    static let gutter: CGFloat = 52

    /// What a scroll to an hour looks for: the hour's label in the gutter.
    /// A bare number would also name the grid lines, which their ForEach
    /// gives ids 0 to 23 and which are all laid out at the top, moved down
    /// only by an offset.
    struct HourMark: Hashable { let hour: Int }

    /// How far the hours are scrolled, and where their viewport starts in
    /// the page's space, for the drags that cross the strip and the hours.
    @State private var scrollY: CGFloat = 0
    @State private var viewportTop: CGFloat = 0
    /// The span a drag across empty time covers so far.
    @State private var selecting: EventSpanData?
    @State private var selectionStart: (column: Int, instant: Int64)?
    /// The hour asked for and not scrolled to yet, and the height the
    /// scroll view shows.
    @State private var pendingHour: Int?
    @State private var shownHeight: CGFloat = 0

    /// What a scroll bar that is always there takes of the width.
    @State private var barWidth: CGFloat = 0

    private func scrollIfReady(_ reader: ScrollViewProxy) {
        guard let hour = pendingHour, shownHeight >= CGFloat(metrics.hour) else { return }
        pendingHour = nil
        reader.scrollTo(HourMark(hour: hour), anchor: .top)
    }

    private func measure(width: CGFloat) -> GridMeasure {
        GridMeasure(
            gutter: Self.gutter, width: width, hour: CGFloat(metrics.hour), viewportTop: viewportTop,
            scrollY: scrollY, days: page.days.map(\.day))
    }

    var body: some View {
        GeometryReader { geometry in
            let columns = max(page.days.count, 1)
            // The headings stand on the columns, which end where a scroll bar
            // that is always there begins.
            let width = max((geometry.size.width - barWidth - Self.gutter) / CGFloat(columns), 1)
            VStack(alignment: .leading, spacing: 0) {
                headings(width: width)
                Divider()
                if !page.tasks.isEmpty {
                    HStack(alignment: .top, spacing: 0) {
                        Text(tr("Tasks"))
                            .font(.caption2).foregroundStyle(.secondary)
                            .frame(width: Self.gutter - 4, alignment: .trailing).padding(.trailing, 4)
                            .padding(.top, 5)
                            .accessibilityAddTraits(.isHeader)
                        TaskLaneView(days: page.tasks, columnWidth: width, model: model)
                    }
                    Divider()
                }
                HStack(alignment: .top, spacing: 0) {
                    Text(page.strip.isEmpty && page.more.filter(\.allDay).isEmpty ? "" : tr("All day"))
                        .font(.caption2).foregroundStyle(.secondary)
                        .frame(width: Self.gutter, alignment: .trailing).padding(.trailing, 4)
                    AllDayStripView(
                        page: page, columnWidth: width, model: model, measure: measure(width: width),
                        open: open, more: more)
                }
                .padding(.vertical, page.strip.isEmpty ? 0 : 2)
                Divider()
                ScrollViewReader { reader in
                    ScrollView {
                        grid(width: width)
                            // The least width keeps the frame to what the scroll
                            // view offers, not to what the columns take.
                            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { inside in
                                barWidth = max(geometry.size.width - inside, 0)
                            }
                    }
                    .onChange(of: scroll, initial: true) {
                        guard let scroll else { return }
                        // The hour arrives with the page, while the scroll
                        // view is still a sliver too short to scroll, and a
                        // scroll asked of it then is lost. The hour waits
                        // until the view shows at least an hour.
                        pendingHour = Int(scroll.hour.rounded(.down))
                        DispatchQueue.main.async { scrollIfReady(reader) }
                    }
                    .onScrollGeometryChange(for: CGFloat.self) { $0.containerSize.height } action: { _, height in
                        shownHeight = height
                        scrollIfReady(reader)
                    }
                    .onScrollGeometryChange(for: CGFloat.self) { $0.contentOffset.y } action: { _, new in
                        scrollY = new
                    }
                    .onGeometryChange(for: CGFloat.self) { $0.frame(in: .named(calendarPage)).minY } action: { new in
                        viewportTop = new
                    }
                }
            }
            .frame(width: geometry.size.width, height: geometry.size.height, alignment: .top)
            .coordinateSpace(.named(calendarPage))
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(page.spoken)
    }

    private func headings(width: CGFloat) -> some View {
        // Top-aligned, so a day with no working place under it keeps its
        // date on the line of the days that have one.
        HStack(alignment: .top, spacing: 0) {
            Color.clear.frame(width: Self.gutter, height: 1)
            ForEach(Array(page.days.enumerated()), id: \.offset) { _, day in
                Button {
                    openDay(day.day)
                } label: {
                    VStack(spacing: 1) {
                        HStack(spacing: 4) {
                            Text(day.weekday.uppercased()).font(.caption).foregroundStyle(.secondary)
                            Text("\(day.number)")
                                .font(.title3.weight(day.today ? .bold : .regular))
                                .foregroundStyle(day.today ? Color.white : Color.primary)
                                .padding(.horizontal, 6)
                                .background(day.today ? accent : .clear, in: Capsule())
                        }
                        if let place = day.place {
                            Text(place).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                        }
                    }
                    .frame(width: width)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(day.spoken)
            }
        }
        .padding(.vertical, 6)
    }

    private func grid(width: CGFloat) -> some View {
        let hour = CGFloat(metrics.hour)
        return HStack(alignment: .top, spacing: 0) {
            VStack(spacing: 0) {
                ForEach(0..<24, id: \.self) { h in
                    Text(h == 0 ? "" : Self.label(h))
                        .font(.caption2).foregroundStyle(.secondary)
                        .frame(width: Self.gutter - 6, height: hour, alignment: .topTrailing)
                        .offset(y: -6)
                        .id(HourMark(hour: h))
                }
            }
            .frame(width: Self.gutter, alignment: .trailing)
            ZStack(alignment: .topLeading) {
                ForEach(0..<24, id: \.self) { h in
                    Rectangle().fill(.quaternary).frame(height: 1).offset(y: CGFloat(h) * hour)
                }
                ForEach(Array(page.days.indices), id: \.self) { column in
                    Rectangle().fill(.quaternary).frame(width: 1, height: hour * 24)
                        .offset(x: CGFloat(column) * width)
                }
                ForEach(Array(page.working.enumerated()), id: \.offset) { _, band in
                    Rectangle().fill(.gray.opacity(0.10))
                        .frame(width: width, height: CGFloat(band.to - band.from) * hour)
                        .offset(x: CGFloat(band.column) * width, y: CGFloat(band.from) * hour)
                }
                emptyTime(width: width)
                ForEach(Array(page.timed.enumerated()), id: \.offset) { _, card in
                    let lane = CGFloat(card.lane), lanes = CGFloat(max(card.lanes, 1))
                    let height = max(CGFloat(card.bottom - card.top) * hour - 1, 20)
                    TimedCardView(
                        card: card,
                        origin: CGPoint(
                            x: CGFloat(card.column) * width + lane * (width / lanes) + 1,
                            y: CGFloat(card.top) * hour + 0.5),
                        size: CGSize(width: width / lanes - 3, height: height),
                        measure: measure(width: width), model: model, open: open)
                }
                ghost(width: width)
                ForEach(Array(page.more.filter { !$0.allDay }.enumerated()), id: \.offset) { _, card in
                    MoreButton(card: card, action: more)
                        .frame(width: width - 4, height: 22)
                        .offset(x: CGFloat(card.column) * width + 2, y: CGFloat(card.top) * hour)
                }
                if let now = page.now {
                    NowLine()
                        .frame(width: width, height: 8)
                        .offset(x: CGFloat(now.column) * width, y: CGFloat(now.hour) * hour - 4)
                }
            }
            .frame(width: width * CGFloat(max(page.days.count, 1)), height: hour * 24, alignment: .topLeading)
        }
    }

    /// "9 AM" or "09:00" would be the person's clock; Rust gives the
    /// hours' words with the blocks, so the gutter keeps to the hour.
    static func label(_ hour: Int) -> String {
        let date = Calendar.current.date(bySettingHour: hour, minute: 0, second: 0, of: Date()) ?? Date()
        return date.formatted(.dateTime.hour())
    }
}

/// The red line at the current time, with a dot at its start.
struct NowLine: View {
    var body: some View {
        ZStack(alignment: .leading) {
            Rectangle().fill(.red).frame(height: 1.5)
            Circle().fill(.red).frame(width: 8, height: 8).offset(x: -4)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

extension TimeGridView {
    /// The empty time under the cards: a click opens quick create on the
    /// half hour it fell in, a drag across it on the span it covers, which
    /// shows as a ghost block while it grows.
    func emptyTime(width: CGFloat) -> some View {
        let measure = measure(width: width)
        return Color.clear
            .contentShape(Rectangle())
            .frame(width: width * CGFloat(max(page.days.count, 1)), height: CGFloat(metrics.hour) * 24)
            .gesture(
                DragGesture(minimumDistance: 0, coordinateSpace: .named(calendarPage))
                    .onChanged { value in
                        let start = selectionStart ?? (
                            measure.column(atX: value.startLocation.x), measure.instant(at: value.startLocation)
                        )
                        selectionStart = start
                        let here = measure.instant(
                            at: CGPoint(x: CGFloat(start.column) * width + Self.gutter + 1, y: value.location.y))
                        if !dragIsClick(dx: Double(value.translation.width), dy: Double(value.translation.height)) {
                            selecting = dragSelection(a: start.instant, b: here)
                        }
                    }
                    .onEnded { value in
                        defer {
                            selecting = nil
                            selectionStart = nil
                        }
                        guard let start = selectionStart else { return }
                        let here = measure.instant(
                            at: CGPoint(x: CGFloat(start.column) * width + Self.gutter + 1, y: value.location.y))
                        let span =
                            dragIsClick(dx: Double(value.translation.width), dy: Double(value.translation.height))
                            ? dragClickSlot(at: start.instant) : dragSelection(a: start.instant, b: here)
                        model.focus(nil)
                        Task { await model.openQuick(span: span) }
                    }
            )
    }

    /// The ghost block over the span quick create points at, which the
    /// popover hangs from, or the span a drag across empty time covers.
    @ViewBuilder
    func ghost(width: CGFloat) -> some View {
        let measure = measure(width: width)
        let span = selecting ?? model.ghost
        if let span, let column = measure.days.indices.last(where: { measure.bounds(ofColumn: $0).0 <= span.start }) {
            let midnight = measure.bounds(ofColumn: column).0
            let top = CGFloat(Double(span.start - midnight) / 3_600_000) * measure.hour
            let height = max(CGFloat(Double(span.end - span.start) / 3_600_000) * measure.hour, 12)
            GhostBlock()
                .frame(width: width - 4, height: height)
                .offset(x: CGFloat(column) * width + 2, y: top)
                .quickPopover(model, anchoredHere: selecting == nil)
        } else if model.quick != nil {
            // Whole days have no block in the hours; the popover hangs from the column's top.
            Color.clear.frame(width: width, height: 1)
                .quickPopover(model, anchoredHere: true)
        }
    }
}

/// The mark of the time quick create points at.
struct GhostBlock: View {
    @Environment(\.accent) private var accent
    var body: some View {
        RoundedRectangle(cornerRadius: 5)
            .fill(accent.opacity(0.18))
            .overlay {
                RoundedRectangle(cornerRadius: 5)
                    .strokeBorder(accent, style: StrokeStyle(lineWidth: 1.5, dash: [4, 3]))
            }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}
