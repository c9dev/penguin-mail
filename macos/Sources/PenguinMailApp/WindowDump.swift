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
                let whole = paintingPanes(of: frame, onto: image) ?? image
                if let png = whole.representation(using: .png, properties: [:]) {
                    try? png.write(to: folder.appendingPathComponent("\(name).png"))
                }
            }
            try? describe(window).write(
                to: folder.appendingPathComponent("\(name).txt"), atomically: true, encoding: .utf8)
        }
    }

    /// The sidebar sits in a glass pane, which the system draws and
    /// `cacheDisplay` leaves transparent, so the picture would show an empty
    /// column. Each pane's content is drawn on its own and set over a
    /// stand-in for the glass: the window's background color. Returns nil
    /// when the window has no such pane.
    private static func paintingPanes(of frame: NSView, onto base: NSBitmapImageRep) -> NSBitmapImageRep? {
        var panes: [NSGlassEffectView] = []
        func collect(_ view: NSView) {
            if let glass = view as? NSGlassEffectView { panes.append(glass) }
            view.subviews.forEach(collect)
        }
        collect(frame)
        guard !panes.isEmpty, let baseImage = base.cgImage else { return nil }
        let scale = CGFloat(base.pixelsWide) / frame.bounds.width
        guard
            let context = CGContext(
                data: nil, width: base.pixelsWide, height: base.pixelsHigh, bitsPerComponent: 8,
                bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return nil }
        // Underneath: the window's background, then each pane's content, so
        // that what the window drew itself (title bar, toolbar, the window's
        // buttons) lies over them as it does on screen.
        let whole = CGRect(x: 0, y: 0, width: base.pixelsWide, height: base.pixelsHigh)
        var backdrop = NSColor.windowBackgroundColor.cgColor
        frame.effectiveAppearance.performAsCurrentDrawingAppearance {
            backdrop = NSColor.windowBackgroundColor.cgColor
        }
        context.setFillColor(backdrop)
        context.fill(whole)
        /// Draws `view` by itself and sets it where it sits in the window.
        func place(_ view: NSView) {
            guard view.bounds.width > 0, view.bounds.height > 0,
                let drawn = view.bitmapImageRepForCachingDisplay(in: view.bounds)
            else { return }
            view.cacheDisplay(in: view.bounds, to: drawn)
            // Frame coordinates, top left first, as the picture is.
            var box = frame.convert(view.bounds, from: view)
            if !frame.isFlipped { box.origin.y = frame.bounds.height - box.maxY }
            let target = CGRect(
                x: box.minX * scale, y: CGFloat(base.pixelsHigh) - box.maxY * scale,
                width: box.width * scale, height: box.height * scale)
            if let picture = drawn.cgImage { context.draw(picture, in: target) }
        }
        for pane in panes {
            guard let content = pane.contentView else { continue }
            place(content)
            // The rows of a list in a pane stay empty in the pane's own
            // picture, so each is drawn on its own, inside the pane.
            var rows: [NSView] = []
            func collectRows(_ view: NSView) {
                if String(describing: type(of: view)) == "ListTableRowView" { rows.append(view) }
                view.subviews.forEach(collectRows)
            }
            collectRows(content)
            context.saveGState()
            var inside = frame.convert(pane.bounds, from: pane)
            if !frame.isFlipped { inside.origin.y = frame.bounds.height - inside.maxY }
            context.clip(
                to: CGRect(
                    x: inside.minX * scale, y: CGFloat(base.pixelsHigh) - inside.maxY * scale,
                    width: inside.width * scale, height: inside.height * scale))
            rows.forEach(place)
            context.restoreGState()
        }
        context.draw(baseImage, in: whole)
        guard let result = context.makeImage() else { return nil }
        return NSBitmapImageRep(cgImage: result)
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
        guard depth < 26, lines < 1600 else { return }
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
