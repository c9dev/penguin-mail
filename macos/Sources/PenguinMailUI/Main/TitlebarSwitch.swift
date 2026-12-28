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
}

extension View {
    /// The sidebar can give back the width of each omitted icon.
    func spaceColumnWidth(_ spaces: Spaces) -> some View {
        let saved = spaces.visible
            ? SpaceSwitchView.width(for: 4) - SpaceSwitchView.width(for: spaces.toggles.count) : 0
        return navigationSplitViewColumnWidth(min: 246 - saved, ideal: 250 - saved, max: 320)
    }

    /// The switch for a sidebar: in the title bar when it is there, else a
    /// bar at the top of the sidebar, under the window buttons.
    func spaceSwitch(_ spaces: Spaces) -> some View {
        modifier(SpaceSwitchPlace(spaces: spaces))
    }

    /// Puts the switch into the title bar of the window this view is in.
    func titlebarSwitch(_ spaces: Spaces, _ season: SeasonModel, _ place: TitlebarSwitch) -> some View {
        background(TitlebarSwitchHost(spaces: spaces, season: season, place: place))
    }
}

private struct SpaceSwitchPlace: ViewModifier {
    let spaces: Spaces
    @Environment(TitlebarSwitch.self) private var place: TitlebarSwitch?

    func body(content: Content) -> some View {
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
}

/// The switch in the season's color. The title bar holds it outside the
/// window's own views, so it hears of the season itself.
private struct SeasonedSwitch: View {
    let spaces: Spaces
    let season: SeasonModel

    var body: some View {
        SpaceSwitchView(spaces: spaces).modifier(SeasonColor(accent: season.dress?.accent))
    }
}

/// An empty view that adds the switch to its window's title bar.
private struct TitlebarSwitchHost: NSViewRepresentable {
    let spaces: Spaces
    let season: SeasonModel
    let place: TitlebarSwitch

    func makeNSView(context: Context) -> HostView {
        let view = HostView()
        view.spaces = spaces
        view.season = season
        view.place = place
        return view
    }

    func updateNSView(_ view: HostView, context: Context) {
        // Read here so that SwiftUI calls this again when either changes.
        // Another space brings a split view of its own, which lays out
        // after this, so its sidebar is read once it has.
        _ = spaces.shown
        view.iconCount = spaces.toggles.count
        view.wanted = spaces.visible
        DispatchQueue.main.async { view.update() }
    }

    @MainActor
    final class HostView: NSView {
        var spaces: Spaces?
        var season: SeasonModel?
        var place: TitlebarSwitch?
        /// The switch is turned on in the settings.
        var wanted = false { didSet { update() } }
        private var switchView: NSHostingView<AnyView>?
        private var observers: [NSObjectProtocol] = []

        /// The room a count on a corner takes at either side.
        private static let corner: CGFloat = 4
        var iconCount = 4
        private var size: CGSize { CGSize(width: SpaceSwitchView.width(for: iconCount) + 2 * Self.corner, height: 34) }
        /// The gap to the right of the window buttons.
        private static let gap: CGFloat = 8 - corner

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            observers.forEach(NotificationCenter.default.removeObserver)
            observers = []
            switchView?.removeFromSuperview()
            switchView = nil
            guard let window, let spaces, let season else { return }
            let hosting = NSHostingView(rootView: AnyView(SeasonedSwitch(spaces: spaces, season: season)))
            hosting.frame.size = size
            hosting.autoresizingMask = [.minYMargin, .maxYMargin]
            // The superview of the window buttons is the title bar's own view.
            guard let bar = window.standardWindowButton(.closeButton)?.superview else { return }
            bar.addSubview(hosting, positioned: .above, relativeTo: nil)
            switchView = hosting
            // Full screen moves the title bar into a window of its own and
            // back, so the switch is put in place again after each move.
            for name in [NSWindow.didEnterFullScreenNotification, NSWindow.didExitFullScreenNotification] {
                observers.append(
                    NotificationCenter.default.addObserver(forName: name, object: window, queue: .main) {
                        [weak self] _ in
                        MainActor.assumeIsolated { self?.update() }
                    })
            }
            // The sidebar folds and opens by resizing the split view it is
            // in, from its button, a menu, a key or a drag of its edge.
            observers.append(
                NotificationCenter.default.addObserver(
                    forName: NSSplitView.didResizeSubviewsNotification, object: nil, queue: .main
                ) { [weak self] note in
                    let split = note.object as? NSView
                    MainActor.assumeIsolated {
                        guard let self, split?.window === self.window else { return }
                        self.update()
                    }
                })
            update()
        }

        /// Whether the window's sidebar is open. A folded sidebar leaves its
        /// view at its old width, so the split view item is asked, not the
        /// view: SwiftUI's geometry of a folded sidebar never changes, and
        /// the switch stayed over the button that opens it again.
        private var sidebarOpen: Bool {
            guard let window, let root = window.contentView else { return false }
            // The split view found last time, while it is still on screen:
            // the window resizes it many times a second while it is dragged.
            if let split, split.window === window, let item = Self.sidebarItem(of: split) {
                return !item.isCollapsed
            }
            var queue = [root]
            while !queue.isEmpty {
                let view = queue.removeFirst()
                if let found = view as? NSSplitView, let item = Self.sidebarItem(of: found) {
                    split = found
                    return !item.isCollapsed
                }
                queue.append(contentsOf: view.subviews)
            }
            return false
        }
        private weak var split: NSSplitView?

        private static func sidebarItem(of split: NSSplitView) -> NSSplitViewItem? {
            (split.delegate as? NSSplitViewController)?.splitViewItems.first { $0.behavior == .sidebar }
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
            switchView.frame.size = size
            switchView.frame.origin = CGPoint(
                x: zoom.frame.maxX + Self.gap,
                y: close.frame.midY - size.height / 2)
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

        func update() {
            guard let switchView else { return }
            let hosted = wanted && sidebarOpen
            switchView.isHidden = !hosted
            position()
            if place?.hosted != hosted { place?.hosted = hosted }
        }
    }
}
