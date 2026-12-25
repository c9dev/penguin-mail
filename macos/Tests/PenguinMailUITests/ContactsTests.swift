import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Contacts' sidebar, list and search, on a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct ContactsTests {
    func demo() throws -> PenguinMail {
        try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
    }

    func opened(_ mail: PenguinMail) async throws -> ContactsModel {
        let model = ContactsModel(mail: mail)
        await model.open()
        try await until("the people") { model.list?.rows.isEmpty == false }
        return model
    }

    @Test func theSwitchHasContactsAndShowsItsSpace() async throws {
        let mail = try demo()
        defer { mail.close() }
        let spaces = Spaces(mail: mail)
        for _ in 0..<300 {
            await spaces.refresh()
            if spaces.toggles.contains(where: { $0.kind == .contacts }) { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        let toggle = try #require(spaces.toggles.first { $0.kind == .contacts })
        #expect(toggle.title == tr("Contacts"))
        await spaces.show(.contacts)
        #expect(spaces.shown == .contacts)
        try await leaveOnMail(spaces)
    }

    @Test func theSidebarDrawsRustsListsGroupsAndAccounts() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        try await until("the sidebar") { model.sidebar != nil }
        let sidebar = try #require(model.sidebar)
        #expect(sidebar.lists.first?.id == "all")
        #expect(sidebar.lists.first?.count == 12)
        #expect(sidebar.accounts.count == 6)
        #expect(sidebar.accounts.allSatisfy { !$0.spoken.isEmpty })
        #expect(model.list?.listId == "all")
        #expect(model.list?.title == sidebar.lists.first?.title)
        await model.show(list: "vips")
        try await until("the VIPs") { model.list?.listId == "vips" }
    }

    @Test func anOffAccountShowsItsStatusWithTurnOn() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        try await until("the sidebar") { model.sidebar != nil }
        let off = try #require(model.sidebar?.accounts.first { $0.state == .off })
        #expect(off.word == tr("Off"))
        await model.show(list: off.id)
        try await until("the account's list") { model.list?.listId == off.id }
        let status = try #require(model.list?.status)
        #expect(status.turnOn == off.account)
        let pictures = ThreadRowRenderTests()
        let drawn = try pictures.render(
            ContactStatus(status: status, model: model), named: "contacts-status", dark: false,
            size: CGSize(width: 320, height: 240))
        #expect(drawn > 200, "the words and the button draw: \(drawn) inked pixels")
    }

    @Test func aSearchDrawsRustsMarks() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        model.search("priya")
        try await until("the search") { model.list?.query == "priya" && model.list?.rows.count == 1 }
        let row = try #require(model.list?.rows.first)
        #expect(ContactMarks.marked(row.name, row.spans) == ["Priya"])
        #expect(model.searchText == "priya")
        // A list change empties the field with Rust's.
        await model.show(list: "all")
        try await until("the whole list") { model.list?.query == "" }
        #expect(model.searchText == "")
    }

    @Test func marksCountCharactersNotBytes() {
        // Rust counts Unicode scalars: the accent is one.
        let spans = [TextSpan(start: 1, len: 2)]
        #expect(ContactMarks.marked("Tomás Faria", spans) == ["om"])
        #expect(ContactMarks.marked("Tomás Faria", [TextSpan(start: 3, len: 2)]) == ["ás"])
        #expect(ContactMarks.marked("Ada", [TextSpan(start: 2, len: 9)]) == ["a"], "a span past the end is cut")
        #expect(ContactMarks.marked("Ada", []) == [])
    }

    @Test func aRowShowsAvatarNameAndChips() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let priya = try #require(model.list?.rows.first { $0.name.hasPrefix("Priya") })
        #expect(priya.accounts.count == 3)
        #expect(priya.face.initials.count == 2)
        let pictures = ThreadRowRenderTests()
        let drawn = try pictures.render(
            ContactRow(row: priya, palette: ["#4f7cac", "#c0623a", "#5b9a6a", "#8a6bb0"]),
            named: "contacts-row", dark: false, size: CGSize(width: 360, height: 48))
        #expect(drawn > 150, "the row draws: \(drawn) inked pixels")
    }

    @Test func aQuickSecondSelectIsNotLostToTheFirst() async throws {
        // Each call from the model went out as a task of its own, and two
        // of them reached Rust in either order: the older select could
        // land last and put the list back on the first row.
        for round in 0..<8 {
            let mail = try demo()
            let model = try await opened(mail)
            defer { model.close(); mail.close() }
            let rows = try #require(model.list?.rows)
            model.select(rows[0].id)
            model.select(rows[1].id)
            try await until("round \(round): the second row's page") {
                if case .person(let page) = model.page {
                    return model.list?.selected == rows[1].id && page.name == rows[1].name
                }
                return false
            }
            // And it stays there once every answer has come.
            try await Task.sleep(for: .milliseconds(150))
            #expect(model.list?.selected == rows[1].id, "round \(round)")
        }
    }

    @Test func theSearchFieldTakesCommandF() async throws {
        let mail = try demo()
        let model = ContactsModel(mail: mail)
        defer { model.close(); mail.close() }
        let before = model.searchRequested
        model.requestSearch()
        #expect(model.searchRequested == before + 1, "the view turns the field on at each count")
    }

    @Test func aClosedModelKeepsNoLateAnswer() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { mail.close() }
        let late = try #require(model.list)
        model.close()
        #expect(model.list == nil)
        model.heard(list: late)
        model.heard(sidebar: ContactsSidebarData(lists: [], groups: [], accounts: []))
        model.heard(page: .empty(listOnly: false))
        #expect(model.list == nil && model.sidebar == nil && model.page == nil)
    }

    @Test func theThreeColumnsRender() async throws {
        let mail = try demo()
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        try await until("the look") { main.listLook != nil }
        let model = main.contacts
        await model.open()
        try await until("the people") { model.list?.rows.isEmpty == false && model.sidebar != nil }
        let palette = main.listLook?.palette ?? []
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let suffix = dark ? "dark" : "light"
            let side = try pictures.render(
                ContactsSidebar(model: main), named: "contacts-sidebar-\(suffix)", dark: dark,
                size: CGSize(width: 220, height: 560))
            let list = try pictures.render(
                ContactList(model: model, palette: palette), named: "contacts-list-\(suffix)",
                dark: dark, size: CGSize(width: 340, height: 560))
            #expect(side > 300, "the sidebar draws: \(side) inked pixels")
            #expect(list > 500, "the list draws: \(list) inked pixels")
        }
    }

    @Test func theApiOffBannerShowsRustsWords() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        #expect(model.bannerWords.title == "Turn on Contacts for your Google project")
        #expect(model.bannerWords.open == "Open Google Cloud" && model.bannerWords.again == "Try Again")
        var opened: [String] = []
        model.openURL = { opened.append($0) }
        // No banner, no button.
        await model.pressBanner()
        #expect(opened.isEmpty)
        model.heard(banner: ApiOffData(service: "people.googleapis.com", enableUrl: "https://console.example/enable"))
        #expect(model.banner != nil && !model.bannerOpened)
        await model.pressBanner()
        #expect(opened == ["https://console.example/enable"], "the first press opens the page")
        #expect(model.bannerOpened, "the button now says Try Again")
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                ContactsBanner(model: model).background(Color(nsColor: .windowBackgroundColor)),
                named: "contacts-banner-\(dark ? "dark" : "light")", dark: dark,
                size: CGSize(width: 560, height: 44))
            #expect(drawn > 100, "the banner draws: \(drawn) inked pixels")
        }
        await model.pressBanner()
        #expect(model.banner == nil && !model.bannerOpened, "the second press asks Google again and hides it")
        #expect(opened.count == 1)
    }

    @Test func aContactsSettingRedrawsTheList() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        let settings = try #require(await SettingsModel.open(mail: mail))
        defer { settings.close(); model.close(); mail.close() }
        let accounts = try await mail.accounts()
        // Every account reads its contacts, then one stops: Rust draws the
        // open Contacts again by itself.
        for account in accounts { await settings.setContacts(account.id, true) }
        try await Task.sleep(for: .seconds(1))
        let before = model.listDraws
        await settings.setContacts(try #require(accounts.first { $0.email == "dana@fastmail.example" }).id, false)
        try await until("a new list") { model.listDraws > before }
    }
}
