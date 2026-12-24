import Foundation
import Network
import Testing

@testable import PenguinMailApp

/// The hidden web view Rust reads unsubscribe pages with, against pages
/// written into the test. `Events` stands in for Rust's object.
@Suite(.serialized) @MainActor
struct UnsubscribeHostTests {
    final class Events: UnsubscribeEvents, @unchecked Sendable {
        private let lock = NSLock()
        private var log: [String] = []
        private var answers: [UInt64: String] = [:]
        private var last: UInt64 = 0
        /// Whether the page may go somewhere on its own.
        var navigate = false
        var confirm = false

        func note(_ line: String) { lock.withLock { log.append(line) } }
        var seen: [String] { lock.withLock { log } }
        func answer(_ token: UInt64) -> String? { lock.withLock { answers[token] } }
        func nextToken() -> UInt64 { lock.withLock { last += 1; return last } }

        func loadStarted() { note("started") }
        func loadFinished() { note("finished") }
        func loadFailed(reason: String) { note("failed:\(reason)") }
        func alerted(message: String) { note("alert:\(message)") }
        func scriptAnswered(token: UInt64, answer: String) {
            lock.withLock { answers[token] = answer }
        }
        func scriptFailed(token: UInt64, reason: String) {
            lock.withLock { answers[token] = "error: \(reason)" }
        }
        /// As Rust's run does: the first page and its redirects may load,
        /// and after that only what Rust says yes to.
        func mayNavigate() async -> Bool { !seen.contains("finished") || navigate }
        func confirms() async -> Bool { confirm }
    }

    /// Where the picture filter compiles in a test.
    static let filters = FileManager.default.temporaryDirectory
        .appendingPathComponent("penguin-mail-host-tests", isDirectory: true)

    func page(_ body: String) -> String {
        "data:text/html;charset=utf-8," + (body.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? "")
    }

    func until(_ what: @autoclosure () -> String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(20)
        while !done() {
            if ContinuousClock.now > limit { Issue.record("timed out: \(what())"); return }
            try await Task.sleep(for: .milliseconds(20))
        }
    }

    /// Runs `script` and waits for what it answered.
    func ask(_ host: UnsubscribeWebHost, _ events: Events, _ script: String) async throws -> String {
        let token = events.nextToken()
        host.run(token: token, script: script)
        try await until("the script's answer") { events.answer(token) != nil }
        return events.answer(token) ?? ""
    }

    func opened(_ body: String) async throws -> (UnsubscribeWebHost, Events) {
        let host = UnsubscribeWebHost(filters: Self.filters)
        let events = Events()
        host.events = events
        host.load(url: page(body))
        try await until("the page \(events.seen) \(host.at())") { events.seen.contains("finished") }
        return (host, events)
    }

    @Test func theHostRunsAScriptInItsOwnWorld() async throws {
        let (host, events) = try await opened("<p id=x>hello</p>")
        defer { host.stop() }
        #expect(try await ask(host, events, "document.getElementById('x').textContent") == "hello")
        #expect(try await ask(host, events, "window.mine = 7; String(window.mine)") == "7")
        #expect(
            try await ask(host, events, "String(typeof window.mine)") == "number",
            "what the script set stays in its world between runs")
    }

    @Test func thePagesOwnScriptCannotSeeTheHostsWorld() async throws {
        let (host, events) = try await opened(
            "<div id=o>waiting</div><script>setTimeout(function(){document.getElementById('o').textContent = typeof window.mine}, 400)</script>")
        defer { host.stop() }
        _ = try await ask(host, events, "window.mine = 7; 'set'")
        try await Task.sleep(for: .milliseconds(800))
        #expect(
            try await ask(host, events, "document.getElementById('o').textContent") == "undefined",
            "the page's script saw nothing of ours")
    }

    @Test func aPageCannotReachOurGlobalsEitherWay() async throws {
        let (host, events) = try await opened("<script>window.pageSays = 'hi'</script>")
        defer { host.stop() }
        #expect(try await ask(host, events, "String(typeof window.pageSays)") == "undefined")
    }

    @Test func theViewKeepsNothingAndEachRunGetsANewOne() async throws {
        let host = UnsubscribeWebHost(filters: Self.filters)
        #expect(host.isPersistent == false)
        let before = host.views
        host.reset()
        try await until("the new view") { host.views == before + 1 }
        #expect(host.isPersistent == false)
    }

    @Test func aResetThrowsTheLoadedPageAway() async throws {
        let (host, events) = try await opened("<p id=x>first</p>")
        defer { host.stop() }
        host.reset()
        try await until("the new view") { host.views == 2 }
        // A fresh view has no page to read.
        let answer = try await ask(host, events, "document.body ? document.body.innerText : ''")
        #expect(answer == "" || answer.hasPrefix("error"), "\(answer)")
    }

    /// A server on this computer that hangs up on whoever calls, and its
    /// port. A port nobody listens on is no stand-in: a CI machine left the
    /// call to one unanswered.
    func serverThatHangsUp() async throws -> (NWListener, UInt16) {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        let listener = try NWListener(using: parameters)
        listener.newConnectionHandler = { $0.cancel() }
        listener.start(queue: .global())
        try await until("the server") { (listener.port?.rawValue ?? 0) != 0 }
        return (listener, try #require(listener.port).rawValue)
    }

    @Test func aPageThatCannotBeReachedSaysSo() async throws {
        let (server, port) = try await serverThatHangsUp()
        defer { server.cancel() }
        let host = UnsubscribeWebHost(filters: Self.filters)
        let events = Events()
        host.events = events
        defer { host.stop() }
        host.load(url: "http://127.0.0.1:\(port)/never")
        try await until("the failure, after \(events.seen)") {
            events.seen.contains { $0.hasPrefix("failed:") }
        }
    }

    /// A page of two files in a folder of their own: `a.html` goes to
    /// `b.html` on its own a moment after it loads.
    func twoPages() throws -> URL {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("penguin-mail-host-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try "<p id=x>here</p><script>setTimeout(function(){location.href='b.html'}, 300)</script>"
            .write(to: folder.appendingPathComponent("a.html"), atomically: true, encoding: .utf8)
        try "<p id=x>there</p>".write(to: folder.appendingPathComponent("b.html"), atomically: true, encoding: .utf8)
        return folder.appendingPathComponent("a.html")
    }

    @Test func aPageThatGoesElsewhereOnItsOwnStaysPut() async throws {
        let first = try twoPages()
        let events = Events()
        let host = UnsubscribeWebHost(filters: Self.filters)
        host.events = events
        defer { host.stop() }
        host.load(url: first.absoluteString)
        try await until("the page") { events.seen.contains("finished") }
        // Rust says no to a move the page makes on its own once it settled.
        events.navigate = false
        try await Task.sleep(for: .milliseconds(1200))
        #expect(try await ask(host, events, "document.getElementById('x').textContent") == "here")
    }

    @Test func aPageMayGoElsewhereWhenRustSaysYes() async throws {
        let first = try twoPages()
        let events = Events()
        events.navigate = true
        let host = UnsubscribeWebHost(filters: Self.filters)
        host.events = events
        defer { host.stop() }
        host.load(url: first.absoluteString)
        try await until("the page") { events.seen.contains("finished") }
        try await until("the second page") { events.seen.filter { $0 == "finished" }.count == 2 }
        #expect(try await ask(host, events, "document.getElementById('x').textContent") == "there")
    }

    @Test func aPageAlertIsHeardAndNeverShown() async throws {
        let (host, events) = try await opened("<script>alert('You are off the list')</script>")
        defer { host.stop() }
        try await until("the alert") { events.seen.contains("alert:You are off the list") }
    }

    @Test func aPageThatAsksToConfirmGetsRustsAnswer() async throws {
        for (said, answer) in [(false, "false"), (true, "true")] {
            let events = Events()
            events.confirm = said
            let host = UnsubscribeWebHost(filters: Self.filters)
            host.events = events
            defer { host.stop() }
            host.load(url: page("<script>document.title = String(confirm('Sure?'))</script>"))
            try await until("the page") { events.seen.contains("finished") }
            #expect(try await ask(host, events, "document.title") == answer)
        }
    }
}
