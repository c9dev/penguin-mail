import Foundation
import Observation
import PenguinMailFFI

/// The pictures beside rows and messages, by address. Rust finds each one,
/// a contact's photo first and then a sender's logo; this asks once per
/// address and keeps what came back until the contacts or the list's look
/// change. Drawing a row asks for nothing: a row's `.task` loads its face.
@MainActor @Observable
public final class Faces {
    public typealias Ask = @MainActor (String, Bool) async -> FaceData?

    @ObservationIgnored private let ask: Ask
    private var found: [String: FaceData] = [:]
    @ObservationIgnored private var settled: Set<String> = []
    /// Counts the times the cache was dropped, so an ask that was out
    /// when it happened is not kept.
    @ObservationIgnored private var generation = 0

    public init(ask: @escaping Ask) {
        self.ask = ask
    }

    public convenience init(mail: PenguinMail) {
        self.init { email, dmarcPassed in
            (try? await mail.face(email: email, dmarcPassed: dmarcPassed)) ?? nil
        }
    }

    private func key(_ avatar: AvatarData) -> String? {
        avatar.faceEmail.map { "\($0)|\(avatar.dmarcPassed)" }
    }

    /// The picture for `avatar` once it has been loaded, else none.
    public func image(for avatar: AvatarData) -> FaceData? {
        key(avatar).flatMap { found[$0] }
    }

    /// Whether any face was found, which is what brings the avatar column
    /// to a list: a list nobody has a picture for shows no column of
    /// initials.
    public var anyFound: Bool { !found.isEmpty }

    /// Asks Rust for `avatar`'s face, once per address.
    public func load(_ avatar: AvatarData) async {
        guard let key = key(avatar), let email = avatar.faceEmail, settled.insert(key).inserted else { return }
        let before = generation
        let face = await ask(email, avatar.dmarcPassed)
        guard before == generation, let face else { return }
        found[key] = face
    }

    /// The contacts or the list's look changed: every picture is asked for again.
    public func forget() {
        generation += 1
        found = [:]
        settled = []
    }
}
