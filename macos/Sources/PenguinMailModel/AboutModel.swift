import Foundation
import Observation
import PenguinMailFFI

/// What the About window says. Rust words all of it, including the file to
/// back up when an account keeps its mail only here; the window draws it.
@MainActor @Observable
public final class AboutModel {
    public private(set) var about: AboutData?
    @ObservationIgnored private let read: @MainActor () async -> AboutData?

    public init(mail: PenguinMail) {
        read = { try? await mail.about() }
    }

    /// For tests: the page comes from `read`.
    public init(read: @escaping @MainActor () async -> AboutData?) {
        self.read = read
    }

    /// Reads the page again each time the window opens, since accounts come
    /// and go.
    public func load() async {
        about = await read()
    }
}
