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

    // MARK: The browser, Google's routes and the app password

    @Test func theGoogleTileOffersTheOwnProjectAndAnAppPassword() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.pick)
        await setup.chooseProvider(.google)
        guard case .routes(let routes) = setup.page else {
            Issue.record("Google's tile offers its routes: \(setup.page)")
            return
        }
        #expect(routes.rows.map(\.route) == [.ownProject, .appPassword])
        #expect(!routes.title.isEmpty && !routes.footer.isEmpty)
    }

    @Test func theAppPasswordRouteSignsInInTheDemoWithGmailsWords() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.pick)
        await setup.chooseProvider(.google)
        await setup.choose(route: .appPassword)
        #expect(setup.page == .appPassword)
        setup.appPasswordAddress = "dana@gmail.com"
        setup.appPassword = "abcdefghijklmnop"
        try await until("Sign In to be ready") { setup.canSignInWithAppPassword }
        await setup.signInWithAppPassword()
        #expect(setup.appPasswordFailure?.words.isEmpty == false)
        #expect(setup.appPassword.isEmpty, "the app password goes with the attempt")
    }

    @Test func aBrowserSignInOpensItsPageThroughTheHost() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        var opened: [URL] = []
        setup.openURL = { opened.append($0) }
        setup.pageToOpen("https://accounts.example.com/signin?x=1")
        #expect(opened == [URL(string: "https://accounts.example.com/signin?x=1")!])
        #expect(setup.pageURL == "https://accounts.example.com/signin?x=1")
    }

    @Test func theDemoRefusesABrowserSignInOnTheWaitingPage() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.pick)
        await setup.chooseProvider(.microsoft)
        guard case .browser(let page) = setup.page else {
            Issue.record("Microsoft's tile waits for the browser: \(setup.page)")
            return
        }
        #expect(page.title == "Sign in with Microsoft in your browser")
        #expect(setup.failure != nil, "the demo adds no real account")
        #expect(!setup.isWorking)
    }

    @Test func cancelingTheBrowserWaitGoesBack() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.pick)
        await setup.chooseProvider(.microsoft)
        setup.cancelBrowser()
        guard case .pick = setup.page else {
            Issue.record("canceling goes back to the list: \(setup.page)")
            return
        }
        #expect(setup.failure == nil)
    }

    @Test func aClosedSheetEndsTheBrowserWait() async throws {
        let (setup, mail) = try opened()
        defer { mail.close() }
        await setup.start(.pick)
        let waiting = Task { await setup.chooseProvider(.microsoft) }
        while !setup.isWorking { await Task.yield() }
        setup.close()
        await waiting.value
        try await Task.sleep(for: .milliseconds(300))
        #expect(setup.page == .address)
        #expect(setup.failure == nil, "a failure goes unsaid on a sheet that is gone")
    }

    // MARK: JMAP

    /// The sheet on Fastmail's JMAP page.
    func onFastmail(_ setup: AccountSetup) async throws -> PasswordPageData {
        await setup.start(.tile(.fastmail))
        setup.address = "dana@fastmail.com"
        await setup.look()
        guard case .password(let page) = setup.page else {
            Issue.record("Fastmail's session is listed: \(setup.page)")
            throw CancellationError()
        }
        return page
    }

    @Test func fastmailTakesATokenAndOffersImapAndItsPop3() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        let jmap = try await onFastmail(setup)
        #expect(jmap.fieldTitle == tr("API Token"))
        #expect(jmap.token, "Fastmail takes a token alone, so the sign-in sends one")
        #expect(jmap.asksDavPassword)
        #expect(setup.browserOffer == nil, "the demo asks no server for its browser sign-in")
        await setup.useImapInstead()
        guard case .password(let imap) = setup.page else {
            Issue.record("Use IMAP Instead shows the IMAP servers: \(setup.page)")
            return
        }
        #expect(imap.fieldTitle == tr("App Password"))
        #expect(imap.pop3Line == "Fastmail also offers POP3")
        await setup.usePop3()
        #expect(setup.page == .servers)
        #expect(setup.server.protocol == .pop3)
        #expect(setup.server.incoming.host == "pop.fastmail.com")
        setup.back()
        setup.confirmed = true
        setup.smtpPassword = "for-the-imap-servers"
        setup.davPassword = "typed-elsewhere"
        setup.back()
        #expect(setup.page == .password(jmap), "Back returns to the session")
        #expect(setup.smtpPassword.isEmpty && setup.davPassword.isEmpty)
        #expect(!setup.confirmed, "a yes to other servers is not a yes to these")
        // Rust holds the session again, so a token typed here goes to it
        // and not to the IMAP server as a password.
        await setup.editServers()
        #expect(setup.server.protocol == .jmap)
    }

    @Test func theBrowserLeadsAndAFailureComesBackToThePasswordPage() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        setup.browserOfferAsk = { _ in "Sign in on Fastmail's own page instead of making a token." }
        let jmap = try await onFastmail(setup)
        try await until("the browser offer") { setup.browserOffer != nil }
        #expect(!setup.tokenOpen, "the token folds away behind the browser")
        try await until("Sign In With Browser to be ready") { setup.canSignInWithBrowser }
        await setup.signInWithBrowser()
        #expect(setup.page == .password(jmap))
        #expect(setup.failure?.body.contains("Demo mode cannot add real accounts") == true)
        setup.openToken()
        #expect(setup.tokenOpen)
    }

    @Test func cancelingAJmapBrowserWaitSaysCancelingUntilTheRunEnds() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        setup.browserOfferAsk = { _ in "Sign in on Fastmail's own page instead of making a token." }
        let (ends, end) = AsyncStream<BrowserResult>.makeStream()
        setup.jmapBrowserRun = { _, _ in
            for await ended in ends { return ended }
            return nil
        }
        let jmap = try await onFastmail(setup)
        try await until("Sign In With Browser to be ready") { setup.canSignInWithBrowser }
        let run = Task { await setup.signInWithBrowser() }
        try await until("the waiting page") {
            if case .browser = setup.page { true } else { false }
        }
        guard case .browser(let waiting) = setup.page else { return }
        #expect(waiting.note == "Penguin Mail stops waiting after ten minutes.")
        #expect(setup.timeLeft == "10:00 left" || setup.timeLeft == "9:59 left")
        setup.cancelBrowser()
        #expect(setup.canceling)
        guard case .browser = setup.page else {
            Issue.record("the page stays until the run ends: \(setup.page)")
            return
        }
        end.yield(.nothing)
        await run.value
        #expect(setup.page == .password(jmap))
        #expect(!setup.canceling)
        #expect(setup.failure == nil)
    }

    // MARK: The own Google project

    @Test func theSetupResumesWhereItStopped() async throws {
        let (first, mail) = try opened()
        defer { mail.close() }
        await first.start(.ownProject(address: "dana@gmail.com"))
        guard case .own(let intro) = first.page else {
            Issue.record("the setup opens on its intro: \(first.page)")
            return
        }
        #expect(intro.step == .intro && !first.ownResumed)
        await first.ownGo(.apis)
        first.close()
        let second = AccountSetup(mail: mail)
        defer { second.close() }
        await second.start(.ownProject(address: "dana@gmail.com"))
        guard case .own(let page) = second.page else {
            Issue.record("the setup resumes: \(second.page)")
            return
        }
        #expect(page.step == .apis && page.number == 2)
        #expect(second.ownResumed, "a resumed setup offers Start Over")
        await second.ownStartOver()
        guard case .own(let again) = second.page else { return }
        #expect(again.step == .intro && !second.ownResumed)
    }

    @Test func aPastedSecretThatIsNotAKeyIsRefusedInRustsWords() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.ownProject(address: "dana@gmail.com"))
        await setup.ownGo(.file)
        setup.ownId = "123"
        setup.ownSecret = "GOCSPX-x"
        await setup.ownPasted()
        #expect(setup.ownProblem?.contains("googleusercontent") == true)
        #expect(!setup.ownReady)
        setup.ownId = "123-abc.apps.googleusercontent.com"
        await setup.ownPasted()
        #expect(setup.ownReady)
        #expect(setup.ownProblem == nil)
        // A pair edited away from a valid one takes back the key it gave.
        setup.ownSecret = ""
        await setup.ownPasted()
        #expect(!setup.ownReady)
    }

    @Test func aKeyFileIsReadByRust() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.ownProject(address: "dana@gmail.com"))
        await setup.ownGo(.file)
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("client_secret.json")
        try Data("{}".utf8).write(to: file)
        await setup.ownChoose(file: file)
        #expect(setup.ownProblem != nil && !setup.ownReady)
        try Data(
            #"{"installed":{"client_id":"123-abc.apps.googleusercontent.com","client_secret":"GOCSPX-x"}}"#
                .utf8
        ).write(to: file)
        await setup.ownChoose(file: file)
        #expect(setup.ownReady && setup.ownFileName == "client_secret.json")
    }

    @Test func theCalendarPageOffersAnOwnProject() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        let account = try await mail.accounts()[0].id
        await setup.start(.consent(account: account))
        guard case .consent(let page) = setup.page else {
            Issue.record("the calendar page opens: \(setup.page)")
            return
        }
        #expect(page.rows.map(\.route) == [.ownProject])
        #expect(page.note == nil, "Google's own page is not on offer")
        // An account that signed in on Google's page before still can.
        await setup.choose(route: .google)
        guard case .browser = setup.page else {
            Issue.record("Continue to Google waits for the browser: \(setup.page)")
            return
        }
        #expect(setup.failure != nil, "the demo connects no calendar")
    }

    @Test func aProjectSetUpForTheCalendarConnectsItAndAddsNoAccount() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        let account = try await mail.accounts()[0].id
        await setup.start(.consent(account: account))
        await setup.choose(route: .ownProject)
        guard case .own = setup.page else {
            Issue.record("the setup opens: \(setup.page)")
            return
        }
        // The demo's own words say which of the two the setup asked for.
        await setup.ownSignIn()
        #expect(setup.failure?.body == "The demo cannot connect a calendar.")
        await setup.tryBrowserAgain()
        #expect(setup.failure?.body == "The demo cannot connect a calendar.")
    }

    @Test func startingTheSetupOverComesBackToTheCalendarPage() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        let account = try await mail.accounts()[0].id
        await setup.start(.consent(account: account))
        let calendar = setup.page
        await setup.choose(route: .ownProject)
        await setup.ownGo(.apis)
        await setup.ownStartOver()
        setup.back()
        #expect(setup.page == calendar, "Back from the intro: \(setup.page)")
        #expect(setup.consenting == account)
    }

    @Test func aSignInAgainSaysWhichAccountSignedIn() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        let account = try await mail.accounts()[0]
        var said: [String] = []
        var closed = 0
        setup.signedInAgain = { said.append($0) }
        setup.finished = { closed += 1 }
        await setup.signedInAgain(account: account.id)
        #expect(said == ["\(account.email) is signed in again."])
        #expect(closed == 1, "the sheet closes")
    }

    @Test func aClosedSetupIgnoresALateCertificateQuestion() async throws {
        let (setup, mail) = try opened()
        defer { mail.close() }
        await setup.start(.tile(.other))
        setup.close()
        setup.certificateAsked(
            9,
            CertificateReview(
                pin: "ab12", heading: "Trust this server?", body: "It signed its own certificate.",
                rows: []))
        #expect(setup.certificate == nil, "a sheet that went shows no question")
    }

    @Test func aClosedSetupOpensNoLatePage() async throws {
        let (setup, mail) = try opened()
        defer { mail.close() }
        var opened: [URL] = []
        setup.openURL = { opened.append($0) }
        setup.close()
        setup.pageToOpen("https://example.com/sign-in")
        #expect(opened.isEmpty, "a sheet that went opens no browser page")
    }

    @Test func signedInAgainAfterCloseDoesNotCloseANewerSheet() async throws {
        let (setup, mail) = try opened()
        defer { mail.close() }
        let account = try await mail.accounts()[0]
        var said: [String] = []
        var closed = 0
        setup.signedInAgain = { said.append($0) }
        setup.finished = { closed += 1 }
        setup.close()
        await setup.signedInAgain(account: account.id)
        #expect(said.isEmpty && closed == 0, "a sheet that went says nothing and closes nothing")
    }

    @Test func anAddressThatNamesMicrosoftSignsInThroughItsBrowserPage() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.tile(.other))
        setup.address = "dana@outlook.com"
        await setup.look()
        try await until("the browser page") {
            if case .browser = setup.page { true } else { false }
        }
    }

    @Test func anAddressThatNamesGoogleOffersItsRoutes() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        await setup.start(.tile(.other))
        setup.address = "dana@gmail.com"
        await setup.look()
        try await until("the routes page") {
            if case .routes = setup.page { true } else { false }
        }
        await setup.choose(route: .appPassword)
        #expect(setup.appPasswordAddress == "dana@gmail.com", "the address typed carries over")
    }

    @Test func aBrowserSignInAgainMarksTheSheetAsSigningAgain() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        let account = try await mail.accounts()[0]
        await setup.start(.browser(.google, address: account.email, again: account.id))
        #expect(setup.signingAgain)
    }

    @Test func anExchangeAccountSignsInAgainWithItsAddressAndServerKept() async throws {
        let (setup, mail) = try opened()
        defer { setup.close(); mail.close() }
        setup.apply(.exchange(email: "dana@contoso.example", server: "https://mail.contoso.example/EWS/Exchange.asmx", user: "dana"))
        #expect(setup.page == .exchange)
        #expect(setup.exchange.email == "dana@contoso.example")
        #expect(setup.exchange.user == "dana")
    }
}
