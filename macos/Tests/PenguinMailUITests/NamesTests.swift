import AppKit
import PenguinMailFFI
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Every control says what it is to VoiceOver, as scripts/a11y-names.sh
/// checks for the GTK app.
@Suite(.serialized, .takesTurns) @MainActor
struct NamesTests {
    /// One part of a window as a screen reader is given it.
    struct Part {
        let role: String, name: String, value: String, selected: Bool, place: String
    }

    static let controls: Set<String> = [
        "AXButton", "AXCheckBox", "AXComboBox", "AXDisclosureTriangle", "AXImage", "AXIncrementor", "AXLink",
        "AXMenuButton", "AXPopUpButton", "AXRadioButton", "AXSlider", "AXTextArea", "AXTextField",
    ]
    /// What macOS draws inside these is its own: the arrows of a stepper, a
    /// date or a scroll bar.
    static let whole: Set<String> = ["AXDateTimeArea", "AXIncrementor", "AXScrollBar"]

    /// Shows `view` in a window behind the others and reads its parts.
    /// SwiftUI answers for a window on the screen, and only once something
    /// that reads the screen has said it is there.
    func parts<V: View>(_ view: V, _ size: CGSize, until ready: ([Part]) -> Bool = { _ in true })
        async throws -> [Part]
    {
        let app = NSApplication.shared
        let reading = NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface")
        app.accessibilitySetValue(true, forAttribute: reading)
        let window = NSWindow(
            contentRect: CGRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: view)
        window.setContentSize(size)
        window.orderBack(nil)
        defer {
            window.close()
            app.accessibilitySetValue(false, forAttribute: reading)
        }
        // A page fills in as its answers arrive: read until two readings
        // in a row agree.
        var last: [Part] = []
        let limit = ContinuousClock.now + .seconds(20)
        while ContinuousClock.now < limit {
            try await Task.sleep(for: .milliseconds(250))
            let now = read(window)
            if ready(now), !now.isEmpty, now.map(\.name) == last.map(\.name) { return now }
            last = now
        }
        return last
    }

    private func read(_ window: NSWindow) -> [Part] {
        var (found, seen): ([Part], [NSObject]) = ([], [])
        func walk(_ any: Any, _ path: [String]) {
            guard let object = any as? NSObject, !seen.contains(where: { $0 === object }) else { return }
            seen.append(object)
            let role = text(object, .role)
            // The other half of a button with a menu is a segment macOS adds.
            if text(object, .subrole) == "AXSegment" { return }
            var name = [text(object, .label), text(object, .title)].first { !$0.isEmpty }
            if name == nil, let label = ask(object, .titleUIElement) as? NSObject {
                name = text(label, .value)
            }
            // An empty field reads its placeholder out.
            let spoken = name ?? text(object, .placeholderValue)
            // The window's own buttons are its direct children.
            if path.count > 1 {
                found.append(
                    Part(
                        role: role, name: spoken, value: text(object, .value), selected: selected(object),
                        place: path.joined(separator: " > ")))
            }
            guard !Self.whole.contains(role) else { return }
            for child in ask(object, .children) as? [Any] ?? [] {
                walk(child, path + [spoken.isEmpty ? role : "\(role) \(spoken)"])
            }
        }
        walk(window, [])
        return found
    }

    /// What a part is asked, with the older name of each question.
    enum Question: String {
        case role = "AXRole", subrole = "AXSubrole", label = "AXDescription", title = "AXTitle", value = "AXValue"
        case titleUIElement = "AXTitleUIElement", placeholderValue = "AXPlaceholderValue", children = "AXChildren"

        var method: Selector {
            let name = "\(self)"
            return NSSelectorFromString("accessibility" + name.prefix(1).uppercased() + name.dropFirst())
        }
    }

    /// A part raises for a question it does not know, so it is asked which
    /// it takes. The rows of a list know only the older way.
    private func ask(_ object: NSObject, _ question: Question) -> Any? {
        if object.responds(to: question.method) { return object.perform(question.method)?.takeUnretainedValue() }
        let older = NSSelectorFromString("accessibilityAttributeValue:")
        return object.responds(to: older) ? object.perform(older, with: question.rawValue)?.takeUnretainedValue() : nil
    }

    private func selected(_ object: NSObject) -> Bool {
        let question = #selector(NSAccessibilityProtocol.isAccessibilitySelected)
        guard object.responds(to: question) else { return false }
        // SwiftUI's parts answer without being of the protocol, and
        // perform() reads no Bool.
        typealias Answer = @convention(c) (NSObject, Selector) -> Bool
        return unsafeBitCast(object.method(for: question), to: Answer.self)(object, question)
    }

    private func text(_ object: NSObject, _ question: Question) -> String {
        let answer = ask(object, question)
        return answer as? String ?? (answer as? NSAttributedString)?.string ?? ""
    }

    /// Fails for each control without a name, and when there are fewer
    /// controls than the window has: a window that gave none passes nothing.
    func named(_ parts: [Part], atLeast count: Int, _ window: String) {
        let controls = parts.filter { Self.controls.contains($0.role) }
        #expect(controls.count >= count, "\(window) gives \(controls.count) controls: \(controls.map(\.name))")
        for part in controls where part.name.isEmpty {
            Issue.record("\(window): \(part.role) \"\(part.value)\" has no name, in \(part.place)")
        }
        // Of a text with both, VoiceOver reads the value and not the name.
        for part in parts where part.role == "AXStaticText" && !part.name.isEmpty && !part.value.isEmpty {
            Issue.record("\(window): \"\(part.name)\" is read as \"\(part.value)\"")
        }
    }

    @Test func theMainWindowsControlsHaveNames() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = MainModel(mail: mail)
        defer { model.stop(); mail.close() }
        await model.start()
        model.select(mailbox: .unified(standard: .inbox))
        let limit = ContinuousClock.now + .seconds(30)
        while model.rows.isEmpty, ContinuousClock.now < limit { try await Task.sleep(for: .milliseconds(10)) }
        let row = try #require(model.rows.first)
        model.select(thread: row.key)
        for space in [SpaceKind.mail, .calendar, .contacts, .tasks] {
            await model.spaces.show(space)
            func subject(_ parts: [Part]) -> Bool { parts.contains { ($0.name + $0.value).contains(row.subject) } }
            let parts = try await parts(MainView(model: model), CGSize(width: 1200, height: 760)) {
                space != .mail || subject($0)
            }
            named(parts, atLeast: 12, "\(space)")
            if space == .mail { #expect(subject(parts), "a row says its subject") }
            #expect(!parts.contains { $0.role == "AXStaticText" && $0.selected }, "a mark on a row selects nothing")
            let on = model.spaces.toggles.filter { toggle in
                parts.contains { $0.role == "AXButton" && $0.name == toggle.spoken && $0.selected }
            }
            #expect(on.map(\.kind) == [space], "the switch says which space shows")
        }
    }

    @Test func theComposersFieldsHaveNames() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        var draft = try await mail.blank(account: nil)
        draft.subject = "Lunch"
        let model = ComposeModel(mail: mail, draft: draft)
        defer { model.stop() }
        model.autosaveDelay = .seconds(600)
        model.body.insertText("At noon.")
        let parts = try await parts(ComposeView(model: model), CGSize(width: 700, height: 500))
        named(parts, atLeast: 8, "the composer")
        #expect(parts.contains { $0.name == tr("Subject") && $0.value == "Lunch" })
        #expect(parts.contains { $0.role == "AXTextArea" && $0.value.contains("At noon.") }, "what is written reads")
    }

    @Test func theSettingsControlsHaveNames() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let model = try #require(await SettingsModel.open(mail: mail))
        defer { model.close(); mail.close() }
        for pane in SettingsModel.Pane.allCases {
            model.selected = pane
            await model.load(pane)
            if pane == .accounts {
                await model.open(account: model.accountsList?.rows.first?.id)
            }
            named(
                try await parts(SettingsWindow(model: model), CGSize(width: 900, height: 700)), atLeast: 3,
                "Settings, \(pane)")
        }
    }

    @Test func aSwitchIsNamedByItsTitleAndLine() async throws {
        let label = LabeledRow(title: "Allow +suffix", line: "For example, user+shop@example.com") { EmptyView() }
        let page = VStack {
            Toggle(isOn: .constant(true)) { label }
            Form { Toggle(isOn: .constant(true)) { label } }.formStyle(.grouped)
        }
        let parts = try await parts(page, CGSize(width: 500, height: 300))
        named(parts, atLeast: 2, "two switches")
        #expect(parts.filter { $0.role == "AXCheckBox" && $0.name.contains("Allow +suffix") }.count == 2)
    }
}
