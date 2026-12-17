import Network
import PenguinMailFFI

/// Tells the core whether the Mac has a network, as the GTK app does with
/// GIO's monitor. Without it, accounts that started offline only notice
/// the network is back when their backoff timer fires.
final class NetworkWatch: @unchecked Sendable {
    private let monitor = NWPathMonitor()

    init(mail: PenguinMail) {
        // The core posts the change to its own thread, so the monitor's
        // queue can call it directly.
        monitor.pathUpdateHandler = { path in
            mail.networkChanged(available: path.status == .satisfied)
        }
        monitor.start(queue: DispatchQueue(label: "penguin-mail.network"))
    }

    func stop() {
        monitor.cancel()
    }
}
