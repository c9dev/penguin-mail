import PenguinMailFFI
import SwiftUI
import Testing

@testable import PenguinMailUI

/// The signature box's Bold, Italic and Link: SwiftUI's selection goes to
/// Rust as scalar offsets and Rust's answer comes back as a selection.
@Suite struct SignatureEditorTests {
    private func range(_ text: String, _ from: Int, _ to: Int) -> TextSelection {
        let start = text.unicodeScalars.index(text.startIndex, offsetBy: from)
        let end = text.unicodeScalars.index(text.startIndex, offsetBy: to)
        return TextSelection(range: start..<end)
    }

    private func selected(_ selection: TextSelection, in text: String) -> String {
        String(text[SignatureMarking.selectedRange(selection, in: text)])
    }

    @Test func boldGoesAroundTheSelectedWord() {
        let text = "Jürgen Smith"
        let marked = SignatureMarking.apply(.bold, to: text, selection: range(text, 7, 12))
        #expect(marked.text == "Jürgen **Smith**")
        #expect(selected(marked.selection, in: marked.text) == "Smith")
    }

    @Test func aLinkSelectsItsAddressSoTypingReplacesIt() {
        let text = "<p>site</p>"
        let marked = SignatureMarking.apply(.link, to: text, selection: range(text, 3, 7))
        #expect(marked.text == "<p><a href=\"https://\">site</a></p>")
        #expect(selected(marked.selection, in: marked.text) == "https://")
    }

    @Test func withNoSelectionTheMarksGoAtTheEnd() {
        let marked = SignatureMarking.apply(.italic, to: "Jane", selection: nil)
        #expect(marked.text == "Jane**")
        #expect(selected(marked.selection, in: marked.text) == "")
    }

    @Test func aMarkComesOffWhatAlreadyWearsIt() {
        let text = "**Jane**"
        let marked = SignatureMarking.apply(.bold, to: text, selection: range(text, 0, 8))
        #expect(marked.text == "Jane")
    }

    @Test func thePreviewShowsTheSignatureAsItGoesOut() {
        let page = signaturePreviewPage(template: "**Dana**\n<email>", email: "dana@example.com", dark: false)
        #expect(page.contains("<strong>Dana</strong>"))
        #expect(page.contains("dana@example.com"))
        #expect(page.contains("script-src 'none'"))
    }
}
