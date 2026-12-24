import AppKit
import PenguinMailFFI
import SwiftUI
import Testing

@testable import PenguinMailUI

/// Summarize and Explain as toolbar buttons.
@Suite(.serialized, .takesTurns) @MainActor
struct AnalysisButtonTests {
    @Test func eachHasAnIconOfItsOwnThatTheSystemDraws() {
        let symbols = AnalysisKind.allCases.map(AnalysisButton.symbol)
        #expect(Set(symbols).count == 2)
        for symbol in symbols {
            #expect(NSImage(systemSymbolName: symbol, accessibilityDescription: nil) != nil, "\(symbol)")
        }
    }

    @Test func itDrawsBeforeAndAfterRustsWordsAreRead() throws {
        for title in [nil, "Summarize this conversation"] {
            let drawn = try ThreadRowRenderTests().render(
                AnalysisButton(kind: .summarize, title: title, enabled: true) {}
                    .labelStyle(.iconOnly).background(.white),
                named: "analysis-\(title == nil ? "waiting" : "ready")", dark: false,
                size: CGSize(width: 60, height: 40))
            #expect(drawn > 20, "\(drawn) inked pixels")
        }
    }
}
