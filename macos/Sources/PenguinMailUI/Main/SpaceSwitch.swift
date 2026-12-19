import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The switch between Mail and the Calendar, a segmented control at the top
/// of the sidebar. Rust says whether it shows, which toggles it has, what
/// each says and counts and which is on.
struct SpaceSwitchView: View {
    let spaces: Spaces

    var body: some View {
        if spaces.visible {
            Picker(
                "",
                selection: Binding(
                    get: { spaces.shown },
                    set: { kind in Task { await spaces.show(kind) } })
            ) {
                ForEach(spaces.toggles, id: \.kind) { toggle in
                    Text(Self.title(toggle))
                        .tag(toggle.kind)
                        .accessibilityLabel(toggle.spoken)
                }
            }
            .pickerStyle(.segmented)
            .controlSize(.small)
            .labelsHidden()
            .padding(.horizontal, 10).padding(.vertical, 6)
        }
    }

    /// The toggle's title with its badge: "Calendar 3".
    static func title(_ toggle: SpaceToggleData) -> String {
        guard let badge = toggle.badgeText else { return toggle.title }
        return "\(toggle.title) \(badge)"
    }
}
