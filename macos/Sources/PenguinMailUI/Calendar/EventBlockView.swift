import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What a block says to VoiceOver, all of it Rust's words: its name, and the
/// hint with its state and the keys that move it.
struct BlockSpeech: Equatable {
    let label: String
    let hint: String

    init(_ block: EventBlockData) {
        label = block.spoken
        hint = block.hint
    }
}

/// One event as a block: tinted with its calendar's color, a bar down its
/// leading edge, the title and the time. Dashed while the invitation is
/// unanswered, struck through when declined or canceled, hatched for out of
/// office, with an icon for focus time and birthdays, and a small clock
/// while a change waits to be sent. Every block is a button.
struct EventBlockView: View {
    @Environment(\.accent) private var accent
    let block: EventBlockData
    let open: (EventSpotData) -> Void
    @Environment(CalendarModel.self) private var calendar: CalendarModel?

    private var tint: Color { block.color.isEmpty ? accent : Color(hex: block.color) }
    private var struck: Bool { block.state == .declined || block.state == .canceled }

    var body: some View {
        Button {
            open(block.spot)
        } label: {
            HStack(alignment: .top, spacing: 4) {
                Rectangle().fill(tint).frame(width: 3)
                VStack(alignment: .leading, spacing: 1) {
                    HStack(spacing: 3) {
                        if let icon = Self.icon(block.look) {
                            Image(systemName: icon).font(.caption2)
                        }
                        Text(block.title)
                            .font(.caption.weight(.medium))
                            .strikethrough(struck)
                            .lineLimit(block.compact ? 1 : 2)
                        if block.pending {
                            Image(systemName: "clock").font(.caption2)
                        }
                    }
                    if !block.compact, !block.time.isEmpty {
                        Text(block.time).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                    } else if block.compact, !block.startTime.isEmpty {
                        Text(block.startTime).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                .padding(.vertical, 2)
                Spacer(minLength: 0)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(tint.opacity(struck ? 0.10 : 0.22))
            .overlay {
                if block.look == .outOfOffice { Hatch(color: tint) }
            }
            .clipShape(RoundedRectangle(cornerRadius: 5))
            .overlay {
                RoundedRectangle(cornerRadius: 5)
                    .strokeBorder(
                        tint.opacity(0.8),
                        style: StrokeStyle(lineWidth: 1, dash: block.state == .unanswered ? [3, 2] : []))
            }
            .opacity(struck ? 0.7 : 1)
        }
        .buttonStyle(.plain)
        // A double click or Return opens the editor where the person may
        // edit it; a single click, or Space, shows the popover.
        .simultaneousGesture(
            TapGesture(count: 2).onEnded { calendar?.edit(block.spot) }
        )
        .onKeyPress(.return) {
            guard let calendar else { return .ignored }
            calendar.edit(block.spot)
            return .handled
        }
        .eventPopover(block.spot)
        .help(block.tooltip)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(BlockSpeech(block).label)
        .accessibilityHint(BlockSpeech(block).hint)
        .accessibilityAddTraits(.isButton)
    }

    static func icon(_ look: EventLookKind) -> String? {
        switch look {
        case .plain, .outOfOffice: nil
        case .focusTime: "scope"
        case .birthday: "gift"
        }
    }
}

/// Diagonal stripes over an out of office block.
struct Hatch: View {
    let color: Color

    var body: some View {
        Canvas { context, size in
            var path = Path()
            var x = -size.height
            while x < size.width {
                path.move(to: CGPoint(x: x, y: size.height))
                path.addLine(to: CGPoint(x: x + size.height, y: 0))
                x += 7
            }
            context.stroke(path, with: .color(color.opacity(0.35)), lineWidth: 1)
        }
        .allowsHitTesting(false)
    }
}
