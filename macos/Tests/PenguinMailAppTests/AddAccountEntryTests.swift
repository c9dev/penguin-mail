import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailApp
@testable import PenguinMailModel

/// Every way into Add Account opens the one sheet.
@Suite(.serialized, .takesTurns) @MainActor
struct AddAccountEntryTests {
    @Test func theSidebarTheMenuAndTheWelcomeOpenTheSameSheet() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        #expect(core.setup == nil)
        // The sidebar's button calls the model's hook; the menu and the
        // welcome call the core.
        core.main.addAccount()
        let first = try #require(core.setup)
        core.addAccount()
        #expect(core.setup === first, "a second press brings the open sheet, not another")
        first.close()
        core.sheetClosed()
        #expect(core.setup == nil)
        core.addAccount(.tile(.fastmail))
        #expect(core.setup?.tile == .fastmail)
    }

    @Test func theWelcomeShowsOnlyWhenRustSaysNoAccountExists() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        await core.main.start()
        defer { core.main.stop() }
        #expect(!core.main.needsWelcome, "the demo has three accounts")
        setenv("MAILRS_DEMO_FIRST_RUN", "1", 1)
        defer { unsetenv("MAILRS_DEMO_FIRST_RUN") }
        // A read already under way answers with the old environment, and the
        // call that finds one running leaves it to read again.
        for _ in 0..<500 where !core.main.needsWelcome {
            await core.main.refreshSidebar()
            try await Task.sleep(for: .milliseconds(10))
        }
        #expect(core.main.needsWelcome)
    }
}
