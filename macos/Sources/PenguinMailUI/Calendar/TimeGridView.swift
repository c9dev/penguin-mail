import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// A day or a week as Calendar.app draws it: the day headings with the
/// working place under each, the all-day strip, the hour gutter, the
/// columns with the hours outside work shaded, the blocks in their lanes
/// and the red line at now. Rust placed every block; this draws them where
/// it said.
struct TimeGridView: View {
    let page: CalendarPageData
    let metrics: CalendarMetricsData
    let scroll: CalendarModel.ScrollRequest?
    let open: (EventSpotData) -> Void
    let openDay: (String) -> Void
    let more: (MoreCardData) -> Void

    static let gutter: CGFloat = 52

    var body: some View {
        GeometryReader { geometry in
            let columns = max(page.days.count, 1)
            let width = max((geometry.size.width - Self.gutter) / CGFloat(columns), 1)
            VStack(spacing: 0) {
                headings(width: width)
                Divider()
                HStack(alignment: .top, spacing: 0) {
                    Text(page.strip.isEmpty && page.more.filter(\.allDay).isEmpty ? "" : tr("All day"))
                        .font(.caption2).foregroundStyle(.secondary)
                        .frame(width: Self.gutter, alignment: .trailing).padding(.trailing, 4)
                    AllDayStripView(page: page, columnWidth: width, open: open, more: more)
                }
                .padding(.vertical, page.strip.isEmpty ? 0 : 2)
                Divider()
                ScrollViewReader { reader in
                    ScrollView {
                        grid(width: width)
                    }
                    .onChange(of: scroll, initial: true) {
                        guard let scroll else { return }
                        reader.scrollTo(Int(scroll.hour.rounded(.down)), anchor: .top)
                    }
                }
            }
            .frame(width: geometry.size.width, height: geometry.size.height, alignment: .top)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(page.spoken)
    }

    private func headings(width: CGFloat) -> some View {
        HStack(spacing: 0) {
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
                                .background(day.today ? Color.accentColor : .clear, in: Capsule())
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
                        .id(h)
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
                ForEach(Array(page.timed.enumerated()), id: \.offset) { _, card in
                    let lane = CGFloat(card.lane), lanes = CGFloat(max(card.lanes, 1))
                    let height = max(CGFloat(card.bottom - card.top) * hour - 1, 20)
                    EventBlockView(block: card.block, open: open)
                        .frame(width: width / lanes - 3, height: height)
                        .offset(
                            x: CGFloat(card.column) * width + lane * (width / lanes) + 1,
                            y: CGFloat(card.top) * hour + 0.5)
                }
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
