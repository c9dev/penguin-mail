import AppKit
import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import ServiceManagement
import SwiftUI
import Testing

@testable import PenguinMailApp
@testable import PenguinMailModel
@testable import PenguinMailUI

/// The icon in the menu bar and Start at Login, against a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct MenuBarIconTests {
    func until(_ what: String, _ done: () async -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(60)
        while !(await done()) {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(20))
        }
    }

    @Test func theIconIsOffUntilThePersonAsksAndTheChoiceIsKept() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let icon = MenuBarIconModel(mail: mail)
        #expect(!icon.shown)
        await icon.refresh()
        #expect(!icon.shown && icon.menu?.shown == false)
        icon.show(true)
        #expect(icon.shown, "at once")
        await icon.refresh()
        #expect(icon.shown)
        // The switch in Settings says the same, and takes it off again.
        let settings = try #require(await SettingsModel.open(mail: mail))
        await settings.load(.sync)
        func isOn() -> Bool? {
            for row in settings.startup.flatMap(\.rows) {
                if case .switch("menu-bar-icon", _, _, let on, _) = row { return on }
            }
            return nil
        }
        #expect(isOn() == true)
        await settings.set("menu-bar-icon", on: false, in: .sync)
        #expect(isOn() == false)
        await icon.refresh()
        #expect(!icon.shown)
    }

    @Test func theMenuListsTheInboxesAndTheCommands() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let icon = MenuBarIconModel(mail: mail)
        try await until("the unread counts") {
            await icon.refresh()
            // The total can come a moment before each inbox's own count.
            return icon.menu?.rows.first?.kind == .inbox
        }
        let menu = try #require(icon.menu)
        #expect(Int(menu.count) != nil)
        #expect(menu.spoken.contains(menu.count))
        let kinds = menu.rows.map(\.kind)
        #expect(kinds.first == .inbox && kinds.last == .quit, "\(menu.rows.map(\.title))")
        for kind in [MenuBarRowKind.markAllRead, .open, .newMessage, .checkMail] { #expect(kinds.contains(kind)) }
        #expect(kinds.contains(.event) == (menu.event != nil))
    }

    @Test func anAnswerFromBeforeTheClickDoesNotPutTheIconBack() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let icon = MenuBarIconModel(mail: mail)
        icon.show(true)
        await icon.refresh()
        let old = try #require(icon.menu)
        let (gate, release) = AsyncStream<Void>.makeStream()
        icon.reader = {
            for await _ in gate { break }
            return old
        }
        let reading = Task { await icon.refresh() }
        await Task.yield()
        icon.show(false)
        release.yield()
        await reading.value
        #expect(!icon.shown)
    }

    @Test func startAtLoginShowsWhatMacOSSays() {
        struct Refused: LocalizedError { var errorDescription: String? { "Refused" } }
        var system = LoginItemState.off
        var refuses = false
        let login = LoginItemModel(
            read: { system },
            change: { on in
                if refuses { throw Refused() }
                system = on ? .needsApproval : .off
            })
        #expect(login.state == .off)
        login.set(true)
        #expect(login.state == .needsApproval && login.failure == nil)
        // Allowed in System Settings meanwhile.
        system = .on
        login.refresh()
        #expect(login.state == .on)
        refuses = true
        login.set(false)
        #expect(login.state == .on && login.failure == "Refused", "the switch does not claim what did not happen")
        #expect(LoginItem.state(.requiresApproval) == .needsApproval)
        #expect(LoginItem.state(.enabled) == .on && LoginItem.state(.notFound) == .off)
        #expect(LoginItem.model(demo: true).state == .unavailable)
    }

    /// A status whose button and menu entry do `step`.
    private func status(_ step: UpdateStep?, page: String? = nil) -> UpdateStatusData {
        let button = UpdateButtonData(title: "Next", step: step, suggested: false)
        return UpdateStatusData(
            menu: button, button: button, busy: step == nil, line: nil, detail: nil, page: page)
    }

    @Test func eachStepAsksRustAndReadsWhereThingsStand() async {
        var now = status(.check)
        var asked: [String] = []
        let page = "https://github.com/c9dev/penguin-mail/releases/tag/v1.2.0"
        let update = UpdateModel(
            core: .init(
                status: { now },
                check: {
                    asked.append("check")
                    now = self.status(.install, page: page)
                    return nil
                },
                install: {
                    asked.append("install")
                    now = self.status(.restart, page: page)
                }))
        #expect(update.menuStep == nil, "nothing to press before Rust answers")
        #expect(update.page.absoluteString.hasSuffix("/releases/latest"))
        await update.take(.check)
        #expect(update.menuStep == .install && update.page.absoluteString == page)
        await update.take(.install)
        #expect(update.menuStep == .restart && asked == ["check", "install"])
    }

    @Test func aRestartWaitsForMailOnItsWayAndStopsAtAnOpenForm() async {
        var answers: [UpdateRestart] = []
        var forms: [Bool] = [], pauses: [UInt32] = [], restarts = 0
        let update = UpdateModel(
            core: .init(
                status: { nil },
                restart: {
                    forms.append($0)
                    return answers.removeFirst()
                },
                pause: { pauses.append($0) }))
        update.restartNow = { restarts += 1 }
        update.formOpen = { true }
        answers = [.ask(line: "Close it")]
        await update.take(.restart)
        #expect(restarts == 0 && update.waiting == "Close it" && forms == [true])
        update.formOpen = { false }
        answers = [.later(seconds: 10, line: "Soon"), .now]
        await update.take(.restart)
        #expect(restarts == 1 && pauses == [10] && update.waiting == nil && forms == [true, false, false])
        answers = [.nothing]
        await update.take(.restart)
        #expect(restarts == 1)
    }

    @Test func aNoticeAboutAReleaseShowsIt() async {
        final class Center: NoticeCenter {
            var posted: [PostedNotice] = []
            func authorize() async -> Bool { true }
            func register(_ categories: [NoticeCategory]) {}
            func add(_ notice: PostedNotice) async -> Bool {
                posted.append(notice)
                return true
            }
            func remove(_ ids: [String]) {}
        }
        let center = Center()
        #expect(await UpdateNotice.post(title: "Out", body: "Get it", on: NoticeDesk(center: center)))
        let responses = NoticeResponses()
        var opened = 0, asked = 0
        responses.showUpdate = { opened += 1 }
        responses.chooseReminder = { _, _ in
            asked += 1
            return .done
        }
        await responses.picked(id: center.posted[0].id, action: nil, target: center.posted[0].target)
        #expect(opened == 1 && asked == 0)
    }

    /// The icon at both states on a light and a dark menu bar, for a look.
    @Test func theIconDrawsInBothColors() throws {
        let icons = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appending(path: "../../../app/data/icons/scalable/apps").standardizedFileURL
        let name = "io.github.c9dev.PenguinMail"
        let plain = try #require(MenuBarIconLabel.image(at: icons.appending(path: "\(name)-symbolic.svg")))
        let unread = try #require(MenuBarIconLabel.image(at: icons.appending(path: "\(name)-unread-symbolic.svg")))
        #expect(plain.isTemplate && unread.isTemplate)
        func bar(_ dark: Bool) -> some View {
            HStack(spacing: 18) {
                Image(nsImage: plain)
                HStack(spacing: 3) {
                    Image(nsImage: unread)
                    Text("7")
                }
                Image(systemName: "wifi")
                Image(systemName: "battery.75percent")
                Text("Wed 23 Dec  9:41")
            }
            .font(.system(size: 13, weight: .medium))
            .foregroundStyle(dark ? Color.white : Color.black)
            .padding(.horizontal, 14).frame(height: 24)
            .background(dark ? Color(white: 0.16) : Color(white: 0.93))
        }
        let renderer = ImageRenderer(content: VStack(spacing: 0) { bar(false); bar(true) })
        renderer.scale = 4
        let image = try #require(renderer.cgImage)
        #expect(image.width > 400)
        guard let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] else { return }
        let data = try #require(NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]))
        try data.write(to: URL(fileURLWithPath: folder).appending(path: "menu-bar-icon.png"))
    }
}
