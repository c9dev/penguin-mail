import AppKit
import PenguinMailModel
import SwiftUI

/// Where the space switch stands: in the window's title bar, on the line of
/// the window buttons, or, where that cannot be, at the top of the sidebar.
/// SwiftUI has no toolbar placement beside the window buttons (the system puts
/// every item of a column after the sidebar), and a title bar accessory
/// there squeezed the toolbar of Contacts until its search field folded. So
/// the switch is a view added to the title bar itself, above the toolbar.
@MainActor @Observable
final class TitlebarSwitch {
    /// The switch is in the title bar, so the sidebars leave their bar out.
    var hosted = false
    /// How wide each sidebar on screen is. A sidebar the person folded away
    /// has no width, and the switch goes with it, as the title bar there
    /// belongs to the toolbar.
    private var widths: [UUID: CGFloat] = [:]

    var sidebarShown: Bool { widths.values.contains { $0 > 40 } }

    func sidebar(_ id: UUID, width: CGFloat?) {
        widths[id] = width
    }
}

extension View {
    /// The switch for a sidebar: in the title bar when it is there, else a
    /// bar at the top of the sidebar, under the window buttons.
    func spaceSwitch(_ spaces: Spaces) -> some View {
        modifier(SpaceSwitchPlace(spaces: spaces))
    }

    /// Puts the switch into the title bar of the window this view is in.
    func titlebarSwitch(_ spaces: Spaces, _ place: TitlebarSwitch) -> some View {
        background(TitlebarSwitchHost(spaces: spaces, place: place))
    }
}

private struct SpaceSwitchPlace: ViewModifier {
    let spaces: Spaces
    @Environment(TitlebarSwitch.self) private var place: TitlebarSwitch?
    @State private var id = UUID()

    func body(content: Content) -> some View {
        Group {
            if place?.hosted == true {
                content
            } else {
                content.safeAreaBar(edge: .top) {
                    SpaceSwitchView(spaces: spaces)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 6)
                }
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { place?.sidebar(id, width: $0) }
        .onDisappear { place?.sidebar(id, width: nil) }
    }
}

/// An empty view that adds the switch to its window's title bar.
private struct TitlebarSwitchHost: NSViewRepresentable {
    let spaces: Spaces
    let place: TitlebarSwitch

    func makeNSView(context: Context) -> HostView {
        let view = HostView()
        view.spaces = spaces
        view.place = place
        return view
    }

    func updateNSView(_ view: HostView, context: Context) {
        // Read here so that SwiftUI calls this again when either changes.
        view.show = spaces.visible && place.sidebarShown
    }

    @MainActor
    final class HostView: NSView {
        var spaces: Spaces?
        var place: TitlebarSwitch?
        var show = false { didSet { update() } }
        private var switchView: NSHostingView<AnyView>?
        private var observers: [NSObjectProtocol] = []
        private var fullScreen = false

        /// The size of the switch: three icons in a capsule, with room for a
        /// count on a corner.
        private static let size = CGSize(width: 98, height: 34)
        /// The gap to the right of the window buttons.
        private static let gap: CGFloat = 8

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            observers.forEach(NotificationCenter.default.removeObserver)
            observers = []
            switchView?.removeFromSuperview()
            switchView = nil
            guard let window, let spaces else { return }
            let hosting = NSHostingView(rootView: AnyView(SpaceSwitchView(spaces: spaces)))
            hosting.frame.size = Self.size
            hosting.autoresizingMask = [.minYMargin, .maxYMargin]
            // The superview of the window buttons is the title bar's own view.
            guard let bar = window.standardWindowButton(.closeButton)?.superview else { return }
            bar.addSubview(hosting, positioned: .above, relativeTo: nil)
            switchView = hosting
            for name in [NSWindow.willEnterFullScreenNotification, NSWindow.didExitFullScreenNotification] {
                observers.append(
                    NotificationCenter.default.addObserver(forName: name, object: window, queue: .main) {
                        [weak self] note in
                        let entering = note.name == NSWindow.willEnterFullScreenNotification
                        MainActor.assumeIsolated {
                            self?.fullScreen = entering
                            self?.update()
                        }
                    })
            }
            update()
        }

        override func layout() {
            super.layout()
            position()
        }

        /// Puts the switch to the right of the window buttons, centered on
        /// them.
        private func position() {
            raise()
            guard let window, let switchView,
                let close = window.standardWindowButton(.closeButton),
                let zoom = window.standardWindowButton(.zoomButton),
                close.superview != nil
            else { return }
            switchView.frame.origin = CGPoint(
                x: zoom.frame.maxX + Self.gap,
                y: close.frame.midY - Self.size.height / 2)
        }

        /// Keeps the switch above the toolbar, which the system puts back on
        /// top of the title bar's other views when it rebuilds itself;
        /// beneath it the switch would get no clicks.
        private func raise() {
            guard let switchView, let bar = switchView.superview, bar.subviews.last !== switchView
            else { return }
            switchView.removeFromSuperview()
            bar.addSubview(switchView, positioned: .above, relativeTo: nil)
        }

        private func update() {
            guard let switchView else { return }
            let hosted = show && !fullScreen
            switchView.isHidden = !hosted
            position()
            if place?.hosted != hosted { place?.hosted = hosted }
        }
    }
}
