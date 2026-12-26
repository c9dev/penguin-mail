import AppKit
import PenguinMailFFI
import SwiftUI
import Testing

@testable import PenguinMailUI

/// Rust's question in a real window: a question with a check box carries it
/// as the system's suppression box, and one without has none.
@Suite(.serialized) @MainActor
struct QuestionAlertTests {
    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(10)
        while !done() {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    /// The titles of the buttons and check boxes in `view` and below it.
    func boxes(in view: NSView) -> [String] {
        var found: [String] = []
        if let button = view as? NSButton, !button.title.isEmpty { found.append(button.title) }
        for child in view.subviews { found += boxes(in: child) }
        return found
    }

    func shown(_ question: QuestionData) async throws -> [String] {
        var remember = false
        let alert = QuestionAlert(
            question: question,
            remember: Binding(get: { remember }, set: { remember = $0 }),
            answer: { _ in })
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: alert.frame(width: 400, height: 300))
        window.makeKeyAndOrderFront(nil)
        defer {
            if let sheet = window.attachedSheet { window.endSheet(sheet) }
            window.orderOut(nil)
            window.contentView = nil
        }
        try await until("the question's sheet") { window.attachedSheet != nil }
        let sheet = try #require(window.attachedSheet?.contentView)
        return boxes(in: sheet)
    }

    func question(remember: String?) -> QuestionData {
        QuestionData(
            heading: "Also Move Sent Messages to Trash?", body: "Why", verb: "Move to Trash",
            destructive: true, token: 1, remember: remember)
    }

    @Test func aQuestionWithACheckBoxShowsIt() async throws {
        let titles = try await shown(question(remember: "Don't Ask Again for This Smart Mailbox"))
        #expect(titles.contains("Don't Ask Again for This Smart Mailbox"), "\(titles)")
        #expect(titles.contains("Move to Trash"), "\(titles)")
    }

    @Test func aQuestionWithoutOneHasNone() async throws {
        let titles = try await shown(question(remember: nil))
        #expect(!titles.contains("Don't Ask Again for This Smart Mailbox"), "\(titles)")
        #expect(titles.contains("Move to Trash"), "\(titles)")
    }
}
