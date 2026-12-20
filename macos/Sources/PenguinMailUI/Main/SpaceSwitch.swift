import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The switch between Mail, the Calendar and Contacts: a rounded capsule of
/// icons at the top of the sidebar, as the GTK app draws it, an envelope, a
/// calendar and a person, the one shown on a round pill.
/// The words are in the tooltip and the spoken name, with the count Rust
/// says. Rust says whether the switch shows, which toggles it has and which
/// is on.
extension View {
    /// The switch at the top of a sidebar, under the window buttons. A toolbar
    /// item cannot sit by the buttons: the system puts every item of a column
    /// after the sidebar, and a title bar accessory there squeezed the
    /// toolbar of Contacts until its search field folded.
    /// A bar, so the list scrolls under it behind the edge effect rather than
    /// through the buttons.
    func spaceSwitch(_ spaces: Spaces) -> some View {
        safeAreaBar(edge: .top) {
            SpaceSwitchView(spaces: spaces)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 6)
        }
    }
}

struct SpaceSwitchView: View {
    let spaces: Spaces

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
    let toggle: SpaceToggleData
    let chosen: Bool
    let choose: () -> Void

    var body: some View {
        Button(action: choose) {
            Image(systemName: SpaceSwitchView.symbol(toggle.kind))
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(chosen ? Color.primary : Color.secondary)
                .frame(width: 34, height: 26)
                .background(chosen ? Color.primary.opacity(0.16) : .clear, in: Capsule())
                .overlay(alignment: .topTrailing) {
                    if let badge = toggle.badgeText {
                        Text(badge)
                            .font(.system(size: 9, weight: .bold))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 4).frame(minWidth: 14, minHeight: 14)
                            .background(Color.accentColor, in: Capsule())
                            .offset(x: 4, y: -4)
                    }
                }
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help(toggle.spoken)
        .accessibilityLabel(toggle.spoken)
        .accessibilityAddTraits(chosen ? [.isButton, .isSelected] : .isButton)
    }
}
