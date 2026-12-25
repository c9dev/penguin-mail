import Foundation
import Observation
import PenguinMailFFI

/// A newer release: where the check for one and its install stand, as Rust
/// words them. The About window, the app menu and the menu bar icon show it.
@MainActor @Observable
public final class UpdateModel {
    /// What Rust is asked. Tests answer in its place.
    public struct Core {
        public var status: @MainActor () async -> UpdateStatusData?
        public var check: @MainActor () async -> String?
        public var install: @MainActor () async -> Void
        public var restart: @MainActor (_ formOpen: Bool) async -> UpdateRestart
        public var pause: @MainActor (_ seconds: UInt32) async -> Void

        public init(
            status: @escaping @MainActor () async -> UpdateStatusData?,
            check: @escaping @MainActor () async -> String? = { nil },
            install: @escaping @MainActor () async -> Void = {},
            restart: @escaping @MainActor (_ formOpen: Bool) async -> UpdateRestart = { _ in .nothing },
            pause: @escaping @MainActor (_ seconds: UInt32) async -> Void = { _ in }
        ) {
            self.status = status
            self.check = check
            self.install = install
            self.restart = restart
            self.pause = pause
        }
    }

    public private(set) var status: UpdateStatusData?
    /// What keeps a restart the person asked for waiting.
    public private(set) var waiting: String?

    @ObservationIgnored private let core: Core
    /// Whether a sheet is up in a window, whose words a quit would lose.
    /// The host sets it.
    @ObservationIgnored public var formOpen: @MainActor () -> Bool = { false }
    /// Quits, and opens the new version. The host sets it.
    @ObservationIgnored public var restartNow: @MainActor () -> Void = {}
    @ObservationIgnored private var restarting = false

    public convenience init(mail: PenguinMail) {
        self.init(
            core: Core(
                status: { try? await mail.updateStatus() },
                check: { (try? await mail.checkForUpdates()) ?? nil },
                install: { try? await mail.installUpdate() },
                restart: { (try? await mail.updateRestart(formOpen: $0)) ?? .nothing },
                pause: { try? await Task.sleep(for: .seconds(Int64($0))) }))
    }

    public init(core: Core) { self.core = core }

    /// Reads where things stand, after Rust said they went on.
    public func refresh() async {
        guard let now = await core.status() else { return }
        if status != now { status = now }
    }

    /// The app menu's entry.
    public var menuTitle: String { status?.menu.title ?? tr("Check for Updates") }
    public var menuStep: UpdateStep? { status?.menu.step }

    /// Does what a button said.
    public func take(_ step: UpdateStep) async {
        switch step {
        case .check: _ = await core.check()
        case .install: await core.install()
        case .restart: await restart()
        }
        await refresh()
    }

    /// Restarts into the new version once nothing would be lost by it. A
    /// message inside its Undo Send delay goes first; an open form stops
    /// the restart, and the person asks again after closing it.
    private func restart() async {
        guard !restarting else { return }
        restarting = true
        defer { restarting = false }
        while true {
            switch await core.restart(formOpen()) {
            case .now:
                waiting = nil
                restartNow()
                return
            case .later(let seconds, let line):
                waiting = line
                await core.pause(seconds)
            case .ask(let line):
                waiting = line
                return
            case .nothing:
                waiting = nil
                return
            }
        }
    }

    /// The page of the release that is out, or of the newest one.
    public var page: URL {
        let latest = URL(string: "https://github.com/c9dev/penguin-mail/releases/latest")!
        return status?.page.flatMap { URL(string: $0) } ?? latest
    }
}
