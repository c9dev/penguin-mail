import AppKit
import WebKit

/// What the tour (`scripts/tour-macos-app.sh`) checks in a window beyond
/// recording it: that each button of the title bar gets the click aimed at
/// it, and that the sidebar button folds the sidebar away and brings it
/// back. Clicks go in as mouse events at a point in the window, so they
/// land wherever AppKit's hit testing sends them, as a person's would. Each
/// problem is a line that starts "penguin-mail: tour problem", which fails
/// the script.
@MainActor
enum TourChecks {
    static func problem(_ line: String) {
        FileHandle.standardError.write(Data("penguin-mail: tour problem \(line)\n".utf8))
    }

    static func note(_ line: String) {
        FileHandle.standardError.write(Data("penguin-mail: tour note \(line)\n".utf8))
    }

    /// The view at the top of the window that frames everything else,
    /// title bar included.
    private static func frame(of window: NSWindow) -> NSView? {
        window.contentView?.superview ?? window.contentView
    }

    /// What a person can click in the title bar: the window's buttons and
    /// each toolbar item the toolbar has room for, by its name.
    static func titlebarTargets(in window: NSWindow) -> [(String, NSView)] {
        var found: [(String, NSView)] = []
        for kind in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
            if let button = window.standardWindowButton(kind), !button.isHidden {
                found.append(("window button \(kind.rawValue)", button))
            }
        }
        guard let toolbar = window.toolbar, toolbar.isVisible else { return found }
        for item in toolbar.visibleItems ?? [] {
            guard let view = item.view, view.window === window, !view.isHidden, view.bounds.width > 4 else {
                continue
            }
            let name = item.label.isEmpty ? item.itemIdentifier.rawValue : item.label
            found.append(("\"\(name)\"", view))
        }
        return found
    }

    /// Whether a click at the middle of `view` reaches it rather than
    /// something drawn over it: the view, one inside it, or the small
    /// host it sits in, as a search field's own button sits in the field.
    static func reaches(_ view: NSView) -> (Bool, NSView?) {
        guard let window = view.window, let root = frame(of: window) else { return (false, nil) }
        let center = view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
        let hit = root.hitTest(root.convert(center, from: nil))
        guard let hit else { return (false, nil) }
        if hit === view || hit.isDescendant(of: view) { return (true, hit) }
        let host = view.isDescendant(of: hit) && hit.bounds.width <= view.bounds.width * 2 + 8
        return (host, hit)
    }

    /// Says which title bar targets a click cannot reach, naming what took
    /// it instead.
    static func checkTitlebar(of window: NSWindow, step: String) {
        for (name, view) in titlebarTargets(in: window) {
            let (ok, hit) = reaches(view)
            if !ok {
                let other = hit.map { String(describing: type(of: $0)) } ?? "nothing"
                problem("\(step): \(name) in the title bar is covered by \(other)")
            }
        }
    }

    /// The toolbar item that folds the sidebar away and brings it back.
    static func sidebarButton(in window: NSWindow) -> NSView? {
        let item = window.toolbar?.visibleItems?.first { item in
            item.itemIdentifier == .toggleSidebar || item.itemIdentifier.rawValue.hasSuffix("toggleSidebar")
        }
        return item?.view
    }

    /// The width of the window's sidebar, zero once it is folded away: the
    /// sidebar item of the split view a navigation split view is made of.
    static func sidebarWidth(in window: NSWindow) -> CGFloat? {
        guard let root = window.contentView else { return nil }
        var queue = [root]
        while !queue.isEmpty {
            let view = queue.removeFirst()
            if let split = view as? NSSplitView, let controller = split.delegate as? NSSplitViewController,
                let sidebar = controller.splitViewItems.first(where: { $0.behavior == .sidebar })
            {
                return sidebar.isCollapsed ? 0 : sidebar.viewController.view.frame.width
            }
            queue.append(contentsOf: view.subviews)
        }
        return nil
    }

    /// How far the tallest scrolled content in `window` is scrolled down,
    /// with its height: in the Calendar that is the day's hours, which
    /// should open at the hour Rust asks for, not at midnight. Nil when no
    /// scroll view holds more than it shows.
    static func deepestScroll(in window: NSWindow) -> (offset: CGFloat, height: CGFloat)? {
        guard let root = window.contentView else { return nil }
        var best: (offset: CGFloat, height: CGFloat)?
        var queue = [root]
        while !queue.isEmpty {
            let view = queue.removeFirst()
            if let scroll = view as? NSScrollView, !scroll.isHidden, let document = scroll.documentView {
                let height = document.frame.height
                if height > scroll.contentView.bounds.height, height > best?.height ?? 0 {
                    best = (scroll.contentView.bounds.origin.y, height)
                }
            }
            queue.append(contentsOf: view.subviews)
        }
        return best
    }

    /// How many characters of text the conversation's page in `window`
    /// holds, read from the page itself: the pictures leave web content
    /// out, so an empty pane there proves nothing. Nil with no page.
    static func pageText(in window: NSWindow) async -> Int? {
        guard let root = window.contentView else { return nil }
        var queue = [root]
        while !queue.isEmpty {
            let view = queue.removeFirst()
            if let web = view as? WKWebView, !web.isHidden, web.bounds.width > 100 {
                let answer = try? await web.evaluateJavaScript("document.body ? document.body.innerText.length : 0")
                return (answer as? Int) ?? (answer as? NSNumber)?.intValue
            }
            queue.append(contentsOf: view.subviews)
        }
        return nil
    }

    /// Clicks the middle of `view` with the mouse, through the window.
    static func click(_ view: NSView) {
        guard let window = view.window else { return }
        let point = view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            if let event = NSEvent.mouseEvent(
                with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
                pressure: type == .leftMouseDown ? 1 : 0)
            {
                window.sendEvent(event)
            }
        }
    }
}
