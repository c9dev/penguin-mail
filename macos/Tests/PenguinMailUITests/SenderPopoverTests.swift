import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The contact card a sender's name opens, on a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct SenderPopoverTests {
    let priya = "priya.shah@gmail.example"

    func demo() throws -> PenguinMail {
        try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
    }

    /// A conversation whose card hosts record what they were asked.
    final class Asked {
        var wrote: [String] = []
        var searched: [String] = []
        var shown: [String] = []
    }

    func conversation(_ mail: PenguinMail, _ asked: Asked, contacts: Bool = true) -> Conversation {
        let conversation = Conversation(mail: mail)
        conversation.writeTo = { asked.wrote.append($0) }
        conversation.searchMail = { asked.searched.append($0) }
        if contacts { conversation.showContact = { asked.shown.append($0) } }
        return conversation
    }

    @Test func theCardShowsRustsNameOrganizationAndPhone() async throws {
        let mail = try demo()
        defer { mail.close() }
        let conversation = conversation(mail, Asked())
        await conversation.openCard(priya)
        let card = try #require(conversation.card).data.contact
        #expect(card.name == "Priya Raman")
        #expect(card.organization == "Fernwood")
        #expect(card.phone == "+351 910 000 000")
        #expect(card.addresses.map(\.address) == ["priya@fernwood.example", priya])
        #expect(card.addresses.map(\.sub) == ["Email", "Other email"])
    }

    @Test func anAddressRowStartsAMessageToIt() async throws {
        let mail = try demo()
        defer { mail.close() }
        let asked = Asked()
        let conversation = conversation(mail, asked)
        await conversation.openCard(priya)
        let card = try #require(conversation.card)
        card.writeTo(priya)
        #expect(asked.wrote == [priya])
        #expect(conversation.card == nil, "the card closes once it chose")
    }

    @Test func allTheirMailSearchesMail() async throws {
        let mail = try demo()
        defer { mail.close() }
        let asked = Asked()
        let conversation = conversation(mail, asked)
        await conversation.openCard(priya)
        try #require(conversation.card).allMail()
        #expect(asked.searched == ["from:\(priya)"], "Rust words the search")
        #expect(conversation.card == nil)
    }

    @Test func showInContactsSwitchesToContacts() async throws {
        let mail = try demo()
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        try await until("the look") { main.listLook != nil }
        // Rust refuses a space until the accounts have started.
        for _ in 0..<300 {
            await main.spaces.refresh()
            if main.spaces.toggles.contains(where: { $0.kind == .contacts }) { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        await main.conversation.openCard(priya)
        let card = try #require(main.conversation.card)
        #expect(card.canShowInContacts)
        card.showInContacts()
        try await until("Contacts on Priya") {
            main.spaces.shown == .contacts
                && main.contacts.list?.rows.first { $0.id == main.contacts.list?.selected }?.name == "Priya Raman"
        }
        #expect(main.conversation.card == nil)
        try await leaveOnMail(main.spaces)
    }

    @Test func aStrangerHasNoShowInContacts() async throws {
        let mail = try demo()
        defer { mail.close() }
        let asked = Asked()
        let conversation = conversation(mail, asked)
        await conversation.openCard("zoe@nowhere.example")
        let card = try #require(conversation.card)
        #expect(card.data.contact.found == nil)
        #expect(!card.canShowInContacts)
        card.showInContacts()
        #expect(asked.shown.isEmpty)
        // A window with no Contacts leaves it out for a known sender too.
        let bare = self.conversation(mail, asked, contacts: false)
        await bare.openCard(priya)
        #expect(try #require(bare.card).canShowInContacts == false)
    }

    @Test func aClosedCardKeepsNoLateRead() async throws {
        let mail = try demo()
        defer { mail.close() }
        let conversation = conversation(mail, Asked())
        var said: [String] = []
        conversation.say = { said.append($0) }
        await conversation.openCard(priya)
        let card = try #require(conversation.card)
        card.say = { said.append($0) }
        let before = card.data
        let toggling = Task { await card.toggleVip() }
        await Task.yield()
        card.stop()
        await toggling.value
        #expect(card.data == before, "a card that was closed takes no late answer")
        #expect(said.isEmpty)
    }

    @Test func theCardRenders() async throws {
        let mail = try demo()
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        try await until("the look") { main.listLook != nil }
        let pictures = ThreadRowRenderTests()
        for address in [priya, "zoe@nowhere.example"] {
            await main.conversation.openCard(address)
            let card = try #require(main.conversation.card)
            for dark in [false, true] {
                let drawn = try pictures.render(
                    SenderPopover(card: card, palette: main.listLook?.palette ?? [], unsubscribe: {}, block: {})
                        .background(Color(nsColor: .windowBackgroundColor)),
                    named: "sender-card-\(address.hasPrefix("zoe") ? "stranger" : "contact")-\(dark ? "dark" : "light")",
                    dark: dark, size: CGSize(width: 320, height: 520))
                #expect(drawn > 500, "the card draws: \(drawn) inked pixels")
            }
        }
    }
}
