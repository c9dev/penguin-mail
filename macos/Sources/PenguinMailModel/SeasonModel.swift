import AppKit
import Observation
import PenguinMailFFI

/// The holiday dressing the main window, in Rust's words and colors: read
/// when the window opens, when a setting changes it, at midnight, and when
/// the system starts or stops asking for less motion. A window that closed
/// keeps no late answer.
@MainActor @Observable
public final class SeasonModel {
    /// Today's dress, none out of season or with Seasonal Touches off.
    public private(set) var dress: SeasonData?
    /// Counts the times the inbox emptied, so a scene on screen sees one.
    public private(set) var bursts = 0

    @ObservationIgnored private let mail: PenguinMail
    @ObservationIgnored private var ticket = 0
    @ObservationIgnored private var stopped = false
    @ObservationIgnored private var burstDue = false
    @ObservationIgnored private var motionTask: Task<Void, Never>?
    /// Whether the system asks for less motion. A test puts its own here.
    @ObservationIgnored var lessMotion: @MainActor () -> Bool = {
        NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    }

    init(mail: PenguinMail) {
        self.mail = mail
    }

    func start() {
        stopped = false
        guard motionTask == nil else { return }
        let center = NSWorkspace.shared.notificationCenter
        let changed = NSWorkspace.accessibilityDisplayOptionsDidChangeNotification
        motionTask = Task { [weak self] in
            for await _ in center.notifications(named: changed) { await self?.refresh() }
        }
    }

    /// Reads today's dress.
    public func refresh() async {
        ticket += 1
        let mine = ticket
        let read = (try? await mail.season(lessMotion: lessMotion())) ?? nil
        guard !stopped, mine == ticket else { return }
        dress = read
    }

    /// The greeting still owed today. Asking counts as showing it.
    func greeting() async -> SeasonGreetingData? {
        (try? await mail.greetSeason()) ?? nil
    }

    /// The greeting's Turn Off. The settings change then strips the window.
    func turnOff() {
        Task { try? await mail.turnSeasonOff() }
    }

    /// The last row left the inbox. The scene may only now come up, so the
    /// burst waits for it.
    func emptied() {
        burstDue = true
        bursts += 1
    }

    /// Whether a burst is owed, which is then taken.
    public func takeBurst() -> Bool {
        defer { burstDue = false }
        return burstDue
    }

    func stop() {
        stopped = true
        motionTask?.cancel()
        motionTask = nil
        dress = nil
    }
}
