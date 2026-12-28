import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The switch between Mail, the Calendar, Contacts and Tasks: a rounded
/// capsule of icons at the top of the sidebar, as the GTK app draws it, an
/// envelope, a calendar, a person and a tick, the one shown on a round pill.
/// The words are in the tooltip and the spoken name, with the count Rust
/// says. Rust says whether the switch shows, which toggles it has and which
/// is on.
struct SpaceSwitchView: View {
    let spaces: Spaces
    /// One icon. Four of them stand between the window buttons and the
    /// sidebar's own button, at the narrowest sidebar too.
    static let icon = CGSize(width: 25, height: 24)
    /// The capsule includes one point between icons and two at either edge.
    static func width(for count: Int) -> CGFloat {
        CGFloat(count) * icon.width + CGFloat(max(0, count - 1)) + 4
    }

    var body: some View {
        if spaces.visible {
            HStack(spacing: 1) {
                ForEach(spaces.toggles, id: \.kind) { toggle in
                    SpaceButton(toggle: toggle, chosen: toggle.kind == spaces.shown) {
                        Task { await spaces.show(toggle.kind) }
                    }
                }
            }
            .padding(2)
            .background(Color.primary.opacity(0.08), in: Capsule())
            .accessibilityElement(children: .contain)
        }
    }

    /// The icon of a space.
    static func symbol(_ kind: SpaceKind) -> String {
        switch kind {
        case .mail: "envelope"
        case .calendar: "calendar"
        case .contacts: "person"
        case .tasks: "checkmark.circle"
        }
    }

    /// The toggle's title with its badge: "Calendar 3".
    static func title(_ toggle: SpaceToggleData) -> String {
        guard let badge = toggle.badgeText else { return toggle.title }
        return "\(toggle.title) \(badge)"
    }
}

/// One icon of the switch, with the count Rust gives it on its corner.
private struct SpaceButton: View {
    @Environment(\.accent) private var accent
    let toggle: SpaceToggleData
    let chosen: Bool
    let choose: () -> Void

    var body: some View {
        Button(action: choose) {
            Image(systemName: SpaceSwitchView.symbol(toggle.kind))
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(chosen ? Color.primary : Color.secondary)
                .frame(width: SpaceSwitchView.icon.width, height: SpaceSwitchView.icon.height)
                .background(chosen ? Color.primary.opacity(0.16) : .clear, in: Capsule())
                .overlay(alignment: .topTrailing) {
                    if let badge = toggle.badgeText {
                        Text(badge)
                            .font(.system(size: 9, weight: .bold))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 4).frame(minWidth: 14, minHeight: 14)
                            .background(accent, in: Capsule())
                            .offset(x: 4, y: -4)
                    }
                }
                .contentShape(Capsule())
                // SwiftUI takes a tick for "selected", which the button of
                // Tasks would say of itself in every space.
                .accessibilityHidden(true)
        }
        .buttonStyle(.plain)
        .help(toggle.spoken)
        .accessibilityLabel(toggle.spoken)
        .accessibilityAddTraits(chosen ? [.isButton, .isSelected] : .isButton)
    }
}
