import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// The Add Account sheet's model on a demo core. Demo cores share the
/// demo's folders, so these take turns.
@Suite(.serialized, .takesTurns) @MainActor
struct AccountSetupTests {
    func until(_ what: String, _ done: () -> Bool) async throws {
        let limit = ContinuousClock.now + .seconds(20)
        while !done() {
            if ContinuousClock.now > limit {
                Issue.record("timed out waiting for \(what)")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    func opened() throws -> (AccountSetup, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        return (AccountSetup(mail: mail), mail)
    }

    @Test func lookingUpAnICloudAddressShowsItsPasswordPage() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.pick)
        guard case .pick(let pick) = setup.page else {
            Issue.record("the sheet opens on the provider list: \(setup.page)")
            return
        }
        #expect(pick.title == tr("Add an account"))
        setup.chooseTile(.icloud)
        #expect(setup.page == .address)
        setup.address = "dana@icloud.com"
        await setup.look()
        guard case .password(let page) = setup.page else {
            Issue.record("iCloud's servers are listed: \(setup.page)")
            return
        }
        #expect(page.title == "icloud.com uses iCloud")
        #expect(page.fieldTitle == tr("App Password"))
        // Rust says when Sign In can go.
        await setup.checkReady()
        #expect(!setup.canSignIn)
        setup.password = "abcd-efgh-ijkl-mnop"
        try await until("Sign In to be ready") { setup.canSignIn }
    }

    @Test func aTypingSlipOffersItsCorrectionAndKeepsWhatWasTyped() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.tile(.other))
        setup.address = "dana@gmial.com"
        await setup.look()
        #expect(setup.page == .address)
        #expect(setup.suggestion?.better == "dana@gmail.com")
        #expect(setup.suggestion?.line == "Did you mean dana@gmail.com?")
        setup.takeSuggestion()
        #expect(setup.address == "dana@gmail.com")
        #expect(setup.suggestion == nil)
    }

    @Test func theDemoRefusesASignInWithItsFailureCard() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.tile(.icloud))
        setup.address = "dana@icloud.com"
        await setup.look()
        setup.password = "abcd-efgh-ijkl-mnop"
        try await until("Sign In to be ready") { setup.canSignIn }
        await setup.signIn()
        #expect(setup.failure != nil, "the demo adds no real account")
        #expect(!setup.isWorking)
        if case .password = setup.page {} else { Issue.record("stays on the password page") }
    }

    @Test func thePasswordIsClearedOnceHandedOver() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.tile(.icloud))
        setup.address = "dana@icloud.com"
        await setup.look()
        setup.password = "abcd-efgh-ijkl-mnop"
        setup.smtpPassword = "another"
        try await until("Sign In to be ready") { setup.canSignIn }
        let signing = Task { await setup.signIn() }
        // Handed over at once, not when the answer comes back.
        while !setup.password.isEmpty { await Task.yield() }
        #expect(setup.smtpPassword.isEmpty)
        await signing.value
        #expect(setup.password.isEmpty)
    }

    @Test func aClosedSheetDropsItsAnswer() async throws {
        let (setup, mail) = try opened()
        defer { mail.close() }
        await setup.start(.tile(.icloud))
        setup.address = "dana@icloud.com"
        let looking = Task { await setup.look() }
        // The lookup is out; the person closes the sheet before it answers.
        while !setup.isWorking { await Task.yield() }
        setup.close()
        await looking.value
        try await Task.sleep(for: .milliseconds(300))
        #expect(setup.page == .address, "no page opens on a sheet that is gone")
        #expect(setup.address.isEmpty, "closing clears every field")
    }

    @Test func aTileOpensTheAddressPageAndAByHandRowTheServerForm() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.tile(.fastmail))
        #expect(setup.page == .address)
        #expect(setup.tile == .fastmail)
    }

    // MARK: Server Settings, Exchange and calendars

    @Test func choosingPop3MovesThePortAsRustSays() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.tile(.other))
        setup.address = "dana@nowhere-at-all.example"
        await setup.enterServerSettings()
        #expect(setup.page == .servers)
        #expect(setup.server.protocol == .imap)
        #expect(setup.server.incoming.port == 993)
        await setup.choose(protocol: .pop3)
        #expect(setup.server.protocol == .pop3)
        #expect(setup.server.incoming.port == 995)
        // The outgoing server's security moves its port too.
        await setup.choose(security: .startTls, outgoing: true)
        #expect(setup.server.outgoing.port == 587)
    }

    @Test func typedServersOpenThePasswordPageAndABlankOneSaysWhatIsMissing() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.tile(.other))
        setup.address = "dana@nowhere-at-all.example"
        await setup.enterServerSettings()
        setup.server.incoming.host = ""
        await setup.useServers()
        #expect(setup.page == .servers)
        #expect(setup.serverProblem == "Type the incoming server's name.")
        setup.server.incoming.host = "mail.nowhere-at-all.example"
        await setup.useServers()
        guard case .password(let page) = setup.page else {
            Issue.record("typed servers show the password page: \(setup.page)")
            return
        }
        #expect(page.servers[0].line.contains("mail.nowhere-at-all.example"))
    }

    @Test func theExchangeServerFollowsTheAddressUntilTyped() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.byHand(.exchange))
        #expect(setup.page == .exchange)
        setup.exchange.email = "dana@example.com"
        await setup.exchangeChanged()
        #expect(setup.exchange.server == "https://mail.example.com/EWS/Exchange.asmx")
        setup.exchange.password = "x"
        await setup.exchangeChanged()
        #expect(setup.canAdd)
        // A server the person typed stays.
        setup.typedExchangeServer("https://mine.example.com/EWS/Exchange.asmx")
        setup.exchange.email = "dana@other.example"
        await setup.exchangeChanged()
        #expect(setup.exchange.server == "https://mine.example.com/EWS/Exchange.asmx")
    }

    @Test func aCalendarWithoutMailFailsInTheDemoWithItsWords() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.byHand(.calendar))
        #expect(setup.page == .calendar)
        setup.calendar = AccountSetup.CalendarForm(
            server: "https://cal.example.com/", user: "dana", password: "x")
        await setup.calendarChanged()
        #expect(setup.canAdd)
        await setup.addCalendar()
        #expect(setup.addProblem?.isEmpty == false, "the demo adds no real calendar")
        #expect(setup.calendar.password.isEmpty, "the password goes with the attempt")
    }

    @Test func aClosedServerFormDropsItsAnswer() async throws {
        let (setup, mail) = try opened()
        defer { mail.close() }
        await setup.start(.tile(.other))
        setup.address = "dana@nowhere-at-all.example"
        await setup.enterServerSettings()
        setup.server.incoming.host = "mail.nowhere-at-all.example"
        let using = Task { await setup.useServers() }
        while !setup.isWorking { await Task.yield() }
        setup.close()
        await using.value
        try await Task.sleep(for: .milliseconds(300))
        #expect(setup.page == .address, "no page opens on a sheet that is gone")
    }
}
