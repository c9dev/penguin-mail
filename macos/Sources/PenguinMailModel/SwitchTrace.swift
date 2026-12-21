import CoreFoundation
import Foundation
import os

/// Times a switch between Mail, the Calendar and Contacts, or from one
/// conversation to another, for finding out where a slow one spends its
/// time. Off unless the person turns it on:
///
///     defaults write io.github.c9dev.PenguinMail TraceSpaceSwitch -bool YES
///
/// It is read at each switch, so no restart is needed. For four seconds after
/// a switch it watches the main thread's run loop and counts every turn that
/// kept the thread busy for 20 ms or more, which is what the person sees as a
/// frozen window. The answer comes as one block in the unified log
/// (subsystem io.github.c9dev.PenguinMail) and in
/// `~/Library/Logs/Penguin Mail/space-switch.log`. It says when Rust
/// answered, when the page or the list of the new space arrived, how long the
/// busy stretches ran and when the window settled. A path in the environment
/// variable PENGUIN_TRACE_SWITCH names the file instead, for runs of the demo.
@MainActor
public final class SwitchTrace {
    static let key = "TraceSpaceSwitch"
    /// How long a run watches, and how long a turn must take to count.
    static let window = Duration.seconds(4)
    static let threshold = Duration.milliseconds(20)

    /// What the window holds that makes a switch cost more: row counts.
    /// The model sets it.
    public var context: () -> String = { "" }

    private let log = Logger(subsystem: "io.github.c9dev.PenguinMail", category: "space-switch")
    private var run: Run?
    private var observer: CFRunLoopObserver?
    private var ticket = 0

    private struct Run {
        let title: String
        let start: ContinuousClock.Instant
        var woke: ContinuousClock.Instant?
        var lines: [String] = []
        var busy = Duration.zero
        var stretches = 0
        var longest = Duration.zero
        var settled = Duration.zero
    }

    public init() {}

    static var isOn: Bool {
        UserDefaults.standard.bool(forKey: key)
            || ProcessInfo.processInfo.environment["PENGUIN_TRACE_SWITCH"] != nil
    }

    /// A switch from `from` to `to` starts now.
    func begin(from: String, to: String) {
        guard Self.isOn else { return }
        finish()
        let now = ContinuousClock.now
        run = Run(title: "\(from) -> \(to)", start: now, woke: now)
        let watcher = CFRunLoopObserverCreateWithHandler(
            nil, CFRunLoopActivity([.afterWaiting, .beforeWaiting]).rawValue, true, 2_100_000
        ) { [weak self] _, activity in
            // Order 2_100_000 runs after Core Animation's commit, so a turn
            // that ends here includes the layout and the drawing it caused.
            MainActor.assumeIsolated { self?.turn(activity) }
        }
        observer = watcher
        CFRunLoopAddObserver(CFRunLoopGetMain(), watcher, .commonModes)
        ticket += 1
        let mine = ticket
        Task { [weak self] in
            try? await Task.sleep(for: Self.window)
            guard let self, self.ticket == mine else { return }
            self.finish()
        }
    }

    /// Something happened that the switch waits for or causes.
    func note(_ what: String) {
        guard var current = run else { return }
        current.lines.append("  +\(Self.ms(ContinuousClock.now - current.start)) ms  \(what)")
        run = current
    }

    private func turn(_ activity: CFRunLoopActivity) {
        guard var current = run else { return }
        let now = ContinuousClock.now
        if activity == .afterWaiting {
            current.woke = now
        } else if let woke = current.woke {
            current.woke = nil
            let length = now - woke
            if length >= Self.threshold {
                current.busy += length
                current.stretches += 1
                current.longest = max(current.longest, length)
                current.settled = now - current.start
                current.lines.append(
                    "  +\(Self.ms(woke - current.start)) ms  main thread busy for \(Self.ms(length)) ms")
            }
        }
        run = current
    }

    /// Writes what the run saw and stops watching.
    func finish() {
        if let observer { CFRunLoopRemoveObserver(CFRunLoopGetMain(), observer, .commonModes) }
        observer = nil
        guard let done = run else { return }
        run = nil
        let extra = context()
        var block = "switch \(done.title): window settled at +\(Self.ms(done.settled)) ms, "
        block += "main thread busy \(Self.ms(done.busy)) ms in \(done.stretches) stretches "
        block += "(longest \(Self.ms(done.longest)) ms)"
        if !extra.isEmpty { block += ", \(extra)" }
        block += "\n" + done.lines.joined(separator: "\n")
        log.notice("\(block, privacy: .public)")
        Self.append(block)
    }

    private static func ms(_ duration: Duration) -> Int {
        Int((duration / .milliseconds(1)).rounded())
    }

    /// The file a block goes to. A path in `PENGUIN_TRACE_SWITCH` names it,
    /// so a run of the demo stays out of the person's own log; any other
    /// value, or the setting, means the log in the Library.
    static func logFile(environment: [String: String], library: URL?) -> URL? {
        if let named = environment["PENGUIN_TRACE_SWITCH"], named.hasPrefix("/") {
            return URL(fileURLWithPath: named)
        }
        return library?.appendingPathComponent("Logs/Penguin Mail/space-switch.log")
    }

    private static func append(_ block: String) {
        let library = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask).first
        guard let file = logFile(environment: ProcessInfo.processInfo.environment, library: library) else {
            return
        }
        try? FileManager.default.createDirectory(
            at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        let stamp = ISO8601DateFormatter().string(from: Date())
        let data = Data("\(stamp) \(block)\n".utf8)
        if let handle = try? FileHandle(forWritingTo: file) {
            defer { try? handle.close() }
            _ = try? handle.seekToEnd()
            try? handle.write(contentsOf: data)
        } else {
            try? data.write(to: file)
        }
    }
}
