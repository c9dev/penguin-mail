import Testing

/// Demo cores share the demo's folders, a sweep of the temporary folder and
/// the process's environment, and Swift Testing runs suites side by side.
/// A test that opens a core takes this gate first, so the suites in every
/// target take turns.
public actor CoreGate {
    public static let shared = CoreGate()

    private var busy = false
    private var waiting: [CheckedContinuation<Void, Never>] = []

    public func run(_ body: @Sendable () async throws -> Void) async throws {
        if busy {
            await withCheckedContinuation { waiting.append($0) }
        }
        busy = true
        defer { release() }
        try await body()
    }

    private func release() {
        if waiting.isEmpty {
            busy = false
        } else {
            // Hands the gate straight on, so it never opens in between.
            waiting.removeFirst().resume()
        }
    }
}

/// Runs each test of the suite, one at a time, through [`CoreGate`].
public struct TakesTurns: SuiteTrait, TestTrait, TestScoping {
    public let isRecursive = true

    public init() {}

    public func provideScope(
        for test: Test, testCase: Test.Case?, performing function: @Sendable () async throws -> Void
    ) async throws {
        // The suite's own scope would hold the gate while its tests wait
        // for it.
        guard testCase != nil else { return try await function() }
        try await CoreGate.shared.run(function)
    }
}

extension Trait where Self == TakesTurns {
    public static var takesTurns: Self { TakesTurns() }
}
