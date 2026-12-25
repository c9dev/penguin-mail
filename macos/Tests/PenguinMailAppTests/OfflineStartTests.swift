import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailApp
@testable import PenguinMailModel

/// Starting with no network: the stored mail shows, each account says it
/// is offline, and the network coming back clears that. Demo cores share
/// the demo's folders and the environment is the process's, so these take
/// turns.
@Suite(.serialized, .takesTurns) @MainActor
struct OfflineStartTests {
    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(30)
        while !done() {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    @Test func anOfflineStartShowsStoredMailAndRetries() async throws {
        setenv("MAILRS_DEMO_NETWORK", "off", 1)
        defer { unsetenv("MAILRS_DEMO_NETWORK") }
        let core = try AppCore.open(demo: true)
        defer { core.close() }
        await core.main.start()
        defer { core.main.stop() }
        try await until("every account to say it is offline") {
            !core.main.accounts.isEmpty
                && core.main.accounts.allSatisfy { $0.status?.line == tr("Offline") }
        }
        try await until("stored mail") { !core.main.rows.isEmpty }
        core.mail.networkChanged(available: true)
        try await until("the accounts to sync again") {
            core.main.accounts.allSatisfy { $0.status == nil }
        }
        #expect(!core.main.rows.isEmpty, "the mail stays while sync retries")
    }

    @Test func aRealCoreWatchesTheNetworkAndADemoDoesNot() async throws {
        let demo = try AppCore.open(demo: true)
        defer { demo.close() }
        #expect(demo.networkWatch == nil)
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent("penguin-mail-watch-\(ProcessInfo.processInfo.processIdentifier)")
        try? FileManager.default.removeItem(at: root)
        try FileManager.default.createDirectory(
            at: root.appendingPathComponent("data"), withIntermediateDirectories: true)
        try FileManager.default.createDirectory(
            at: root.appendingPathComponent("config"), withIntermediateDirectories: true)
        setenv("MAILRS_DATA_DIR", root.appendingPathComponent("data").path, 1)
        setenv("MAILRS_CONFIG", root.appendingPathComponent("config/config.toml").path, 1)
        defer {
            unsetenv("MAILRS_DATA_DIR")
            unsetenv("MAILRS_CONFIG")
            try? FileManager.default.removeItem(at: root)
        }
        let real = try AppCore.open(demo: false)
        defer { real.close() }
        #expect(real.networkWatch != nil)
    }
}
