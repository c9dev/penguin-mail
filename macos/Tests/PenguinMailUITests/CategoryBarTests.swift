import PenguinMailFFI
import Testing

@testable import PenguinMailUI

/// The icons of the category chips, which follow the GTK app's: Focused and
/// Other are worded tabs and have none.
@Suite @MainActor struct CategoryBarTests {
    @Test func theGmailCategoriesKeepAnIconEach() {
        let icons = [CategoryKind.all, .primary, .updates, .promotions, .social].map(CategoryBar.symbol)
        #expect(icons == ["tray", "person", "bell", "tag", "person.2"])
    }

    @Test func focusedAndOtherAreWordsOnly() {
        #expect(CategoryBar.symbol(.focused) == nil)
        #expect(CategoryBar.symbol(.other) == nil)
    }
}
