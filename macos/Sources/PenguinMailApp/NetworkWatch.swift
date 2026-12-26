import AppKit
import Network
import PenguinMailFFI

/// Tells the core whether the Mac has a network, and when it woke from
/// sleep, as the GTK app does with GIO's monitor. Without the first,
/// accounts that started offline only notice the network is back when their
/// backoff timer fires; without the second, a Mac that slept with Wi-Fi up
/// keeps dead sockets, since the path often does not change across sleep.
/// The core gathers a burst of these into one reset of the connections.
final class NetworkWatch: @unchecked Sendable {
    private let monitor = NWPathMonitor()
    private var wake: NSObjectProtocol?
    private let center: NotificationCenter

    convenience init(mail: PenguinMail) {
        self.init(
            changed: { mail.networkChanged(available: $0) },
            woke: { mail.connectionsStirred() },
            center: NSWorkspace.shared.notificationCenter)
    }

    /// `changed` hears each answer of the system's path monitor, `woke`
    /// each wake from sleep announced on `center`.
    init(
        changed: @escaping @Sendable (Bool) -> Void, woke: @escaping @Sendable () -> Void,
        center: NotificationCenter
    ) {
        self.center = center
        // The core posts the change to its own thread, so the monitor's
        // queue can call it directly.
        monitor.pathUpdateHandler = { path in
            changed(path.status == .satisfied)
        }
        monitor.start(queue: DispatchQueue(label: "penguin-mail.network"))
        wake = center.addObserver(
            forName: NSWorkspace.didWakeNotification, object: nil, queue: nil
        ) { _ in woke() }
    }

    func stop() {
        monitor.cancel()
        if let wake { center.removeObserver(wake) }
        wake = nil
    }
}
