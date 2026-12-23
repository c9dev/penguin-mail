import Foundation
import Observation
import PenguinMailFFI

/// The check for a newer release: where it stands, as Rust words it. The
/// About window, the app menu and the menu bar icon show it. The app opens
/// the release's page and installs nothing itself.
@MainActor @Observable
public final class UpdateModel {
    public private(set) var status: UpdateStatusData?
    /// What the last check the person asked for answered.
    public private(set) var answer: String?

    @ObservationIgnored private let read: @MainActor () async -> UpdateStatusData?
    @ObservationIgnored private let ask: @MainActor () async -> String?

    public convenience init(mail: PenguinMail) {
        self.init(
            read: { try? await mail.updateStatus() },
            ask: { (try? await mail.checkForUpdates()) ?? nil })
    }

    public init(
        read: @escaping @MainActor () async -> UpdateStatusData?, ask: @escaping @MainActor () async -> String?
    ) {
        self.read = read
        self.ask = ask
    }

    /// Reads where the check stands, after Rust said it went on.
    public func refresh() async {
        guard let now = await read() else { return }
        if status != now { status = now }
    }

    /// Whether this copy looks for releases at all: the demo and a copy
    /// Homebrew updates do not.
    public var canCheck: Bool { status?.canCheck ?? false }

    public var isChecking: Bool { status?.checking ?? false }

    /// What the About window says under the version.
    public var line: String? { status?.offer?.title ?? status?.line ?? answer }

    /// Asks for a newer release now.
    public func check() async {
        guard canCheck, !isChecking else { return }
        answer = nil
        answer = await ask()
        await refresh()
    }

    /// The page of the release that is out, or of the newest one.
    public var page: URL {
        let latest = URL(string: "https://github.com/c9dev/penguin-mail/releases/latest")!
        return status?.offer.flatMap { URL(string: $0.page) } ?? latest
    }
}
