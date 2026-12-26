import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The named space the time grid's pointer positions are measured in: the
/// all-day strip and the hours share it, so a drag can cross between them.
let calendarPage = "calendarPage"

/// What the time grid's drags need to turn a pointer position into an
/// instant: the sizes it was drawn with, how far the hours are scrolled
/// and where they start under the all-day strip.
struct GridMeasure: Equatable {
    var gutter: CGFloat
    var width: CGFloat
    var hour: CGFloat
    /// Where the hours' viewport starts, in the page's space.
    var viewportTop: CGFloat = 0
    var scrollY: CGFloat = 0
    var days: [String]

    /// The column under `x`, kept inside the days shown.
    func column(atX x: CGFloat) -> Int {
        guard !days.isEmpty, width > 0 else { return 0 }
        return min(max(Int(((x - gutter) / width).rounded(.down)), 0), days.count - 1)
    }

    /// Whether `point` is over the hours rather than the strip above them.
    func inHours(_ point: CGPoint) -> Bool { point.y >= viewportTop }

    /// The hours into its day a pointer height `y` reaches.
    func hours(atY y: CGFloat) -> Double {
        Double((y - viewportTop + scrollY) / hour)
    }

    /// The instant under `point`, by Rust's clock.
    func instant(at point: CGPoint) -> Int64 {
        instant(inColumn: column(atX: point.x), y: point.y)
    }

    /// The instant at height `y` of one column's day.
    func instant(inColumn column: Int, y: CGFloat) -> Int64 {
        dragInstant(day: days[column], hours: hours(atY: y))
    }

    /// Where `day`'s midnight and the next one fall.
    func bounds(ofColumn column: Int) -> (Int64, Int64) {
        (dragInstant(day: days[column], hours: 0), dragInstant(day: days[column], hours: 24))
    }
}

/// One drag of a card in the hours, from the press to the release.
struct TimedDrag {
    let block: EventBlockData
    let grab: DragGrabData
    let startColumn: Int

    init(block: EventBlockData, pressInCard: CGPoint, cardHeight: CGFloat, pointer: Int64, column: Int) {
        self.block = block
        let handle = dragHandleAt(y: Double(pressInCard.y), height: Double(cardHeight))
        grab = dragGrab(handle: handle, start: block.spot.start, end: block.end, pointer: pointer)
        startColumn = column
    }

    /// The column a drag is over: the body follows the pointer, an edge stays
    /// in the column the drag began in, as GTK's does.
    private func columnOf(_ point: CGPoint, in measure: GridMeasure) -> Int {
        guard grab.handle != .move else { return measure.column(atX: point.x) }
        return min(max(startColumn, 0), max(measure.days.count - 1, 0))
    }

    /// Where the card is drawn with the pointer at `point`: its span, and
    /// the column it is over.
    func following(_ point: CGPoint, in measure: GridMeasure) -> (column: Int, span: EventSpanData) {
        let column = columnOf(point, in: measure)
        return (column, dragFollow(grab: grab, pointer: measure.instant(inColumn: column, y: point.y)))
    }

    /// Where the card lands on release at `point`: on a quarter hour in the
    /// column's day, or all-day when the pointer left the hours upward.
    func landing(at point: CGPoint, in measure: GridMeasure) -> EventSpanData {
        let column = columnOf(point, in: measure)
        // Only the body goes to the strip; an edge that slips above the hours
        // stays in them.
        if grab.handle == .move && !measure.inHours(point) {
            return dragAllDayOn(day: measure.days[column])
        }
        let (from, to) = measure.bounds(ofColumn: column)
        return dragSettle(
            grab: grab, pointer: measure.instant(inColumn: column, y: point.y), dayStart: from, dayEnd: to)
    }
}

/// A card in the hours, which a drag moves or stretches. The card follows
/// the pointer through Rust's `dragFollow`, resists past the day's edges by
/// Rust's band, lands where `dragSettle` says, and stays there while Rust
/// asks and writes.
struct TimedCardView: View {
    let card: TimedBlockData
    let origin: CGPoint
    let size: CGSize
    let measure: GridMeasure
    let model: CalendarModel
    let open: (EventSpotData) -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var drag: TimedDrag?
    @State private var shown: (column: Int, span: EventSpanData)?
    @State private var stripColumn: Int?

    var body: some View {
        let landed = model.landed[card.block.spot]
        let place = position(landed)
        EventBlockView(block: card.block, open: open)
            .frame(width: size.width, height: size.height)
            .opacity(opacity(landed))
            .offset(x: place.x, y: place.y)
            .highPriorityGesture(gesture, isEnabled: model.draggable(card.block))
            .animation(drag == nil && !reduceMotion ? .snappy(duration: 0.18) : nil, value: landed)
            .zIndex(drag == nil ? 0 : 1)
    }

    /// Where the card is drawn: under the pointer during a drag, at its
    /// landing after one until Rust has written it, at home otherwise.
    private func position(_ landed: EventSpanData?) -> CGPoint {
        if let shown {
            return CGPoint(
                x: CGFloat(shown.column) * measure.width + 1,
                y: top(of: shown.span, column: shown.column))
        }
        if let landed, !landed.allDay {
            let column = column(of: landed)
            return CGPoint(x: CGFloat(column) * measure.width + 1, y: top(of: landed, column: column))
        }
        return origin
    }

    private func opacity(_ landed: EventSpanData?) -> Double {
        if drag != nil { return stripColumn == nil ? 0.85 : 0.5 }
        return landed?.allDay == true ? 0 : 1
    }

    /// The column whose day holds the span's start.
    private func column(of span: EventSpanData) -> Int {
        measure.days.indices.last { measure.bounds(ofColumn: $0).0 <= span.start } ?? 0
    }

    private func top(of span: EventSpanData, column: Int) -> CGFloat {
        let midnight = measure.bounds(ofColumn: column).0
        let raw = CGFloat(Double(span.start - midnight) / 3_600_000) * measure.hour
        return CGFloat(dragBanded(top: Double(raw), height: Double(size.height), day: Double(measure.hour * 24)))
    }

    private var gesture: some Gesture {
        DragGesture(minimumDistance: 8, coordinateSpace: .named(calendarPage))
            .onChanged { value in
                let press = pointInCard(value.startLocation)
                if drag == nil {
                    let column = measure.column(atX: value.startLocation.x)
                    drag = TimedDrag(
                        block: card.block, pressInCard: press, cardHeight: size.height,
                        pointer: measure.instant(at: value.startLocation), column: column)
                    model.focus(card.block.spot)
                }
                guard let drag else { return }
                if measure.inHours(value.location) || drag.grab.handle != .move {
                    shown = drag.following(value.location, in: measure)
                    stripColumn = nil
                } else {
                    stripColumn = measure.column(atX: value.location.x)
                }
            }
            .onEnded { value in
                defer {
                    drag = nil
                    shown = nil
                    stripColumn = nil
                }
                guard let drag else { return }
                if model.release(card.block.spot, dx: Double(value.translation.width), dy: Double(value.translation.height)) {
                    return
                }
                let landing = drag.landing(at: value.location, in: measure)
                Task { await model.move(card.block.spot, to: landing) }
            }
    }

    /// Where a point in the page's space falls inside the card.
    private func pointInCard(_ point: CGPoint) -> CGPoint {
        CGPoint(
            x: point.x - measure.gutter - origin.x,
            y: point.y - measure.viewportTop + measure.scrollY - origin.y)
    }
}

/// An all-day card in the strip, which a drag moves by days, stretches at
/// either end, or drops among the hours to give it a time.
struct StripCardView: View {
    let card: StripCardData
    let measure: GridMeasure
    let model: CalendarModel
    let open: (EventSpotData) -> Void
    let size: CGSize
    let origin: CGPoint

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var days = 0
    @State private var edge: DragEdgeKind?
    @State private var dragging = false

    var body: some View {
        let block = card.block
        EventBlockView(block: block, open: open)
            .frame(width: size.width + stretch.1, height: size.height)
            .offset(x: origin.x + stretch.0, y: origin.y)
            .highPriorityGesture(gesture, isEnabled: model.draggable(block))
            .zIndex(dragging ? 1 : 0)
            .animation(dragging || reduceMotion ? nil : .snappy(duration: 0.18), value: days)
    }

    /// The card's left shift and width change for the days dragged.
    private var stretch: (CGFloat, CGFloat) {
        let by = CGFloat(days) * measure.width
        switch edge {
        case nil: return (by, 0)
        case .start?: return (by, -by)
        case .end?: return (0, by)
        }
    }

    private var gesture: some Gesture {
        DragGesture(minimumDistance: 8, coordinateSpace: .named(calendarPage))
            .onChanged { value in
                if !dragging {
                    dragging = true
                    model.focus(card.block.spot)
                    let local = value.startLocation.x - measure.gutter - 4 - origin.x
                    edge = dragEdgeAt(x: Double(local), width: Double(size.width))
                }
                days = Int((value.translation.width / measure.width).rounded())
            }
            .onEnded { value in
                defer {
                    dragging = false
                    days = 0
                    edge = nil
                }
                let block = card.block
                if model.release(block.spot, dx: Double(value.translation.width), dy: Double(value.translation.height)) {
                    return
                }
                let landing: EventSpanData
                if measure.inHours(value.location), edge == nil, block.allDay {
                    landing = dragTimedAt(at: measure.instant(at: value.location))
                } else {
                    landing = dragStripLanding(
                        start: block.spot.start, end: block.end, allDay: block.allDay, edge: edge,
                        days: Int64(days), zone: block.zone)
                }
                Task { await model.move(block.spot, to: landing) }
            }
    }
}
