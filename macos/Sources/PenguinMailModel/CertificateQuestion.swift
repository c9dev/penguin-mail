import Foundation
import Observation
import PenguinMailFFI

/// The question whether to accept a certificate the system refused, with
/// the facts Rust gathered. It is answered once; closing whatever asked it
/// is an answer of no.
@MainActor @Observable
public final class CertificateQuestion: Identifiable {
    public let review: CertificateReview
    /// Nil while the person has not answered.
    public private(set) var result: Bool?
    private let answer: @MainActor (Bool) -> Void

    public init(review: CertificateReview, answer: @escaping @MainActor (Bool) -> Void) {
        self.review = review
        self.answer = answer
    }

    /// Accept This Certificate.
    public func accept() { settle(true) }

    /// Cancel, or closing the sheet.
    public func cancel() { settle(false) }

    private func settle(_ accepted: Bool) {
        guard result == nil else { return }
        result = accepted
        answer(accepted)
    }
}
