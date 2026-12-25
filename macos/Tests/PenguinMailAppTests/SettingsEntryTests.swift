import AppKit
import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailApp
@testable import PenguinMailModel

/// The app's side of Settings: its window opens the core's side, the style
/// dresses the app, and closing the app closes every sheet.
@Suite(.serialized, .takesTurns) @MainActor
struct SettingsEntryTests {
    @Test func theStyleFollowsTheSetting() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close(); NSApp.appearance = nil }
        await core.settingsAppeared()
        let settings = try #require(core.settings)
        await settings.choose("style", 2, in: .appearance)
        await core.applyAppearance()
        #expect(NSApp.appearance?.name == .darkAqua)
        await settings.choose("style", 1, in: .appearance)
        await core.applyAppearance()
        #expect(NSApp.appearance?.name == .aqua)
    }

    @Test func closingTheAppClosesEverySheet() async throws {
        let core = try AppCore.open(demo: true)
        await core.settingsAppeared()
        core.hideMyEmail()
        let outlook = try #require(try await core.mail.accounts().first { $0.email.contains("outlook") })
        await core.addSharedMailbox(owner: outlook.id)
        #expect(core.settings != nil && core.hiding != nil && core.sharing != nil)
        core.close()
        #expect(core.settings == nil)
        #expect(core.hiding == nil)
        #expect(core.sharing == nil)
        #expect(core.switching == nil)
    }

    @Test func aDoubleClickOpensOneSharedMailboxSheet() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        let outlook = try #require(try await core.mail.accounts().first { $0.email.contains("outlook") })
        let first = Task { await core.addSharedMailbox(owner: outlook.id) }
        // The first press is waiting on the core when the second comes.
        await Task.yield()
        var secondDone = false
        let second = Task {
            await core.addSharedMailbox(owner: outlook.id)
            secondDone = true
        }
        for _ in 0..<5 { await Task.yield() }
        #expect(secondDone, "the second press waited on the core to open a sheet of its own")
        await first.value
        await second.value
        #expect(core.sharing != nil)
    }

    @Test func aSettingsWindowThatClosedBeforeTheCoreAnsweredLeavesNothingOpen() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        let opening = Task { await core.settingsAppeared() }
        // The window's task runs as far as the core's answer, then the
        // window goes.
        await Task.yield()
        core.settingsClosed()
        await opening.value
        #expect(core.settings == nil, "the window was gone before the core answered")
    }

    @Test func aSettingsWindowReopenedWhileTheFirstOpenAnswersStillGetsItsModel() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        let first = Task { await core.settingsAppeared() }
        await Task.yield()
        core.settingsClosed()
        let second = Task { await core.settingsAppeared() }
        await first.value
        await second.value
        #expect(core.settings != nil, "the window that is on screen has no model")
    }

    @Test func showRulesOpensSettingsOnTheRulesOfThatAccount() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        var shown = 0
        core.showSettings = { shown += 1 }
        let gmail = try #require(try await core.mail.accounts().first { $0.email.contains("example.com") })
        core.main.showRules(gmail.id)
        #expect(shown == 1)
        await core.settingsAppeared()
        let settings = try #require(core.settings)
        #expect(settings.selected == .rules)
        #expect(settings.rules?.account == gmail.id)
        // Open again with the window already there.
        core.main.showRules(gmail.id)
        #expect(shown == 2)
    }

    @Test func theSwitchedLineOffersShowRulesWhenRulesWentOff() async throws {
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        core.main.say("Switched", button: .init(title: "Show Rules") {})
        #expect(core.main.toastButton?.title == "Show Rules")
        core.main.say("Another line")
        #expect(core.main.toastButton == nil, "a later line carries no button")
        core.main.say("Again", button: .init(title: "Show Rules") {})
        core.main.dismissToast()
        #expect(core.main.toastButton == nil)
    }

    @Test func anAutomaticReplyOpensOnceAndClosesWithTheApp() async throws {
        let core = try AppCore.open(demo: true)
        let gmail = try #require(try await core.mail.accounts().first { $0.email.contains("example.com") })
        async let first: Void = core.autoReply(account: gmail.id)
        async let second: Void = core.autoReply(account: gmail.id)
        _ = await (first, second)
        #expect(core.autoReplying != nil)
        core.close()
        #expect(core.autoReplying == nil)
    }
}
