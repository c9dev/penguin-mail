import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The all-day entries over the grid: a row per lane, each card across the
/// days it covers, and Rust's "N more" cards where a lane overflows.
struct AllDayStripView: View {
    let page: CalendarPageData
    let columnWidth: CGFloat
    let model: CalendarModel
    let measure: GridMeasure
    let open: (EventSpotData) -> Void
    let more: (MoreCardData) -> Void

    static let row: CGFloat = 24

    var body: some View {
        let rows = max(Int(page.stripRows), 1)
        ZStack(alignment: .topLeading) {
            ForEach(Array(page.strip.enumerated()), id: \.offset) { _, card in
                StripCardView(
                    card: card, measure: measure, model: model, open: open,
                    size: CGSize(
                        width: CGFloat(card.end - card.first) * columnWidth - 4, height: Self.row - 3),
                    origin: CGPoint(x: CGFloat(card.first) * columnWidth + 2, y: CGFloat(card.lane) * Self.row))
            }
            ForEach(Array(page.more.filter(\.allDay).enumerated()), id: \.offset) { _, card in
                MoreButton(card: card, action: more)
                    .frame(
                        width: CGFloat(card.endColumn - card.column) * columnWidth - 4,
                        height: Self.row - 3
                    )
                    .offset(x: CGFloat(card.column) * columnWidth + 2, y: CGFloat(card.lane) * Self.row)
            }
        }
        .frame(
            width: columnWidth * CGFloat(max(page.days.count, 1)),
            height: CGFloat(rows) * Self.row + 4, alignment: .topLeading)
    }
}

/// An "N more" card.
struct MoreButton: View {
    let card: MoreCardData
    let action: (MoreCardData) -> Void

    var body: some View {
        Button {
            action(card)
        } label: {
            Text(card.label)
                .font(.caption2.weight(.medium))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 5)
                .background(.quaternary, in: RoundedRectangle(cornerRadius: 5))
        }
        .buttonStyle(.plain)
        .modifier(MoreEventsHost(card: card))
        .accessibilityLabel(card.spoken)
    }
}
