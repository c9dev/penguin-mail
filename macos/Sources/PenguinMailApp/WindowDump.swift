import AppKit

/// What the tour (`scripts/tour-macos-app.sh`) records of the windows on
/// screen: a picture of each, drawn by the app from its own views, and a
/// text file with the toolbar's items, which of them fit, and the view
/// tree. The app reads nothing of the screen, so it needs no permission, and
/// a window that drew nothing shows as an empty tree. Web content lives in
/// another process and is not in the pictures.
@MainActor
enum WindowDump {
    static func write(step: String, into folder: URL) {
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for (index, window) in NSApp.windows.enumerated() where window.isVisible && window.frame.width > 100 {
            let name = "\(step)-\(index)-\(slug(window.title))"
            if let frame = window.contentView?.superview ?? window.contentView,
                let image = frame.bitmapImageRepForCachingDisplay(in: frame.bounds)
            {
                frame.cacheDisplay(in: frame.bounds, to: image)
                if let png = image.representation(using: .png, properties: [:]) {
                    try? png.write(to: folder.appendingPathComponent("\(name).png"))
                }
            }
            try? describe(window).write(
                to: folder.appendingPathComponent("\(name).txt"), atomically: true, encoding: .utf8)
        }
    }

    private static func slug(_ title: String) -> String {
        let kept = title.map { $0.isLetter || $0.isNumber ? $0 : "-" }
        return String(String(kept).prefix(30))
    }

    private static func describe(_ window: NSWindow) -> String {
        var text = "window \"\(window.title)\" \(Int(window.frame.width))x\(Int(window.frame.height))"
        text += window.isKeyWindow ? " key\n" : "\n"
        // Where typing would go, and in a text view, where its cursor is.
        if let responder = window.firstResponder {
            text += "first responder \(type(of: responder))"
            if let field = responder as? NSTextView {
                text += " cursor \(field.selectedRange().location) of \(field.string.count)"
                text += " line \"\(field.string.prefix(40).replacingOccurrences(of: "\n", with: "|"))\""
            }
            text += "\n"
        }
        if let toolbar = window.toolbar {
            let shown = Set((toolbar.visibleItems ?? []).map { ObjectIdentifier($0) })
            text += "toolbar \"\(toolbar.identifier)\": \(toolbar.visibleItems?.count ?? 0) of \(toolbar.items.count) items fit\n"
            for item in toolbar.items {
                let fits = shown.contains(ObjectIdentifier(item)) ? "shown " : "hidden"
                let width =
                    (item as? NSSearchToolbarItem).map { "\(Int($0.searchField.frame.width))pt search field" }
                    ?? item.view.map { "\(Int($0.frame.width))pt" } ?? "-"
                text += "  \(fits) \(item.itemIdentifier.rawValue) \"\(item.label)\" \(width)\n"
            }
        } else {
            text += "no toolbar\n"
        }
        if let root = window.contentView?.superview ?? window.contentView {
            var lines = 0
            tree(root, depth: 0, into: &text, lines: &lines)
        }
        return text
    }

    private static func tree(_ view: NSView, depth: Int, into text: inout String, lines: inout Int) {
        guard depth < 14, lines < 800 else { return }
        lines += 1
        var line = String(repeating: " ", count: depth * 2) + String(describing: type(of: view))
        line += " \(Int(view.frame.width))x\(Int(view.frame.height))"
        if view.isHidden { line += " hidden" }
        if let button = view as? NSButton, !button.title.isEmpty { line += " title=\"\(button.title)\"" }
        if let field = view as? NSTextField, !field.stringValue.isEmpty {
            line += " text=\"\(field.stringValue.prefix(40))\""
        }
        if let label = view.accessibilityLabel(), !label.isEmpty { line += " label=\"\(label)\"" }
        text += line + "\n"
        for child in view.subviews { tree(child, depth: depth + 1, into: &text, lines: &lines) }
    }
}
