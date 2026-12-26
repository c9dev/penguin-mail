import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// How far a pull past the top of the list has come.
struct PullIndicator: View {
    let pull: PullData

    var body: some View {
        VStack(spacing: 6) {
            Text(pull.words).font(.callout)
            ProgressView(value: min(pull.fraction, 1)).frame(width: 150)
        }
        .padding(.horizontal, 14).padding(.vertical, 8)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10))
        .padding(.top, 8)
        .allowsHitTesting(false)
        .accessibilityElement(children: .combine)
    }
}

/// Behind the message list, hears the touchpad over it. SwiftUI's own
/// `refreshable` does nothing to a list on a Mac. The scrolling goes on to
/// the list untouched.
struct PullWatcher: NSViewRepresentable {
    let pull: ListPull
    let enabled: Bool

    func makeNSView(context: Context) -> PullWatcherView { PullWatcherView(pull: pull) }

    func updateNSView(_ view: PullWatcherView, context: Context) { view.enabled = enabled }

    static func dismantleNSView(_ view: PullWatcherView, coordinator: ()) { view.enabled = false }
}

final class PullWatcherView: NSView {
    private let pull: ListPull
    private var monitor: Any?
    /// The list, found when the fingers go down.
    private weak var list: NSScrollView?

    var enabled = false {
        didSet {
            guard enabled != oldValue else { return }
            if enabled {
                monitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { [weak self] event in
                    MainActor.assumeIsolated { self?.hear(event) }
                    return event
                }
            } else {
                if let monitor { NSEvent.removeMonitor(monitor) }
                monitor = nil
                pull.ended()
            }
        }
    }

    init(pull: ListPull) {
        self.pull = pull
        super.init(frame: .zero)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("made in code") }

    /// A gesture belongs to the list when it starts over it.
    private func hear(_ event: NSEvent) {
        if event.phase.contains(.began) {
            let over = event.window === window && bounds.contains(convert(event.locationInWindow, from: nil))
            list = over ? listOnScreen() : nil
        }
        guard list != nil else { return }
        take(event)
    }

    /// A mouse wheel has no phase and the glide after a flick has only a
    /// momentum one, so neither is a pull.
    func take(_ event: NSEvent) {
        if event.phase.contains(.began) { pull.began() }
        if !event.phase.isDisjoint(with: [.began, .changed]) {
            pull.moved(atTop: atTop, dx: -event.scrollingDeltaX, dy: -event.scrollingDeltaY)
        }
        if !event.phase.isDisjoint(with: [.ended, .cancelled]) { pull.ended() }
    }

    /// The list shows its first row, or is pulled past it. The clip view
    /// knows how far up it goes, which the header over the list changes.
    var atTop: Bool {
        guard let clip = (list ?? listOnScreen())?.contentView else { return false }
        var far = clip.bounds
        far.origin.y = -100_000
        return clip.bounds.minY <= clip.constrainBoundsRect(far).minY + 0.5
    }

    /// The table that `List` draws its rows in, where this view is.
    func listOnScreen() -> NSScrollView? {
        guard let root = window?.contentView else { return nil }
        let here = convert(bounds, to: nil)
        let center = NSPoint(x: here.midX, y: here.midY)
        var looked = [root]
        while let view = looked.popLast() {
            if let scroll = view as? NSScrollView, scroll.documentView is NSTableView,
                scroll.convert(scroll.bounds, to: nil).contains(center)
            {
                return scroll
            }
            looked.append(contentsOf: view.subviews)
        }
        return nil
    }
}
