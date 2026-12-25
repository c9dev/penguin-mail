import Observation
import PenguinMailFFI

/// A touchpad pull past the top of the message list. Rust says how far it
/// has come and when it checks for mail; this holds the answer for the view.
@MainActor @Observable
public final class ListPull {
    /// What the indicator shows, while there is a pull.
    public private(set) var shown: PullData?
    @ObservationIgnored private let gesture = PullGesture()
    @ObservationIgnored private let check: () -> Void

    public init(check: @escaping () -> Void) { self.check = check }

    public func began() {
        gesture.begin()
        show(nil)
    }

    /// The fingers moved by `dx` and `dy` points, up being negative.
    public func moved(atTop: Bool, dx: Double, dy: Double) {
        let now = gesture.scroll(atTop: atTop, dx: dx, dy: dy)
        show(now)
        if now?.check == true { check() }
    }

    public func ended() {
        gesture.end()
        show(nil)
    }

    /// Every scroll of the list comes through here, so what is the same is
    /// not written again.
    private func show(_ pull: PullData?) {
        if shown?.fraction != pull?.fraction || shown?.words != pull?.words { shown = pull }
    }
}
