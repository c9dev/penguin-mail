import Foundation
import Testing

@testable import PenguinMailModel

/// Where a timed switch is written: the person's log, or the file a run of
/// the demo names so that it stays out of that log.
@Suite @MainActor
struct SwitchTraceTests {
    let library = URL(fileURLWithPath: "/Users/someone/Library")

    @Test func aPathInTheEnvironmentNamesTheFile() {
        let file = SwitchTrace.logFile(
            environment: ["PENGUIN_TRACE_SWITCH": "/tmp/run/switch.log"], library: library)
        #expect(file?.path == "/tmp/run/switch.log")
    }

    @Test func anyOtherValueKeepsTheLogInTheLibrary() {
        let own = "/Users/someone/Library/Logs/Penguin Mail/space-switch.log"
        #expect(SwitchTrace.logFile(environment: ["PENGUIN_TRACE_SWITCH": "1"], library: library)?.path == own)
        #expect(SwitchTrace.logFile(environment: [:], library: library)?.path == own)
    }

    @Test func noLibraryAndNoPathWritesNothing() {
        #expect(SwitchTrace.logFile(environment: [:], library: nil) == nil)
    }
}
