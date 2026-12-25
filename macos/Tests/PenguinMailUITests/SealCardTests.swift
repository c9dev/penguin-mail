import PenguinMailFFI
import Testing

@testable import PenguinMailUI

/// The card above a signed or encrypted message. SwiftUI builds no
/// accessibility tree for a view nobody sees, so what a screen reader is
/// given is tested where it is made.
@Suite @MainActor struct SealCardTests {
    @Test func theCardSaysItsToneToAScreenReader() {
        let good = SealData(
            title: "Signed by Ada Lovelace <ada@example.test>", detail: "This is one of your own keys.",
            tone: .good, toneName: "Checked")
        #expect(
            SealCard.spoken(good)
                == "Checked. Signed by Ada Lovelace <ada@example.test>. This is one of your own keys.")
        let bad = SealData(title: "The signature does not match", detail: nil, tone: .bad, toneName: "Warning")
        #expect(SealCard.spoken(bad) == "Warning. The signature does not match", "no detail, no trailing stop")
    }
}
