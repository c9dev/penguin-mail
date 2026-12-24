import AppKit
import PenguinMailFFI
@testable import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailUI

/// Draws Add Account's pages off screen, to look at. With
/// `PENGUIN_RENDER_DIR` set the pictures land there; without it the pages
/// are still drawn, which shows they build their views.
@Suite(.serialized, .takesTurns) @MainActor
struct AccountPagesRenderTests {
    /// Draws `view` in a window nobody sees, so the controls that AppKit
    /// draws (fields, forms, scrolling) appear as they do on screen.
    func render<V: View>(_ view: V, named name: String, size: CGSize = CGSize(width: 560, height: 560))
        throws
    {
        let host = NSHostingView(
            rootView: view.frame(width: size.width, height: size.height)
                .background(Color(nsColor: .windowBackgroundColor)))
        let window = NSWindow(
            contentRect: CGRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered,
            defer: false)
        window.appearance = NSAppearance(named: .aqua)
        window.contentView = host
        host.frame = CGRect(origin: .zero, size: size)
        host.layoutSubtreeIfNeeded()
        host.displayIfNeeded()
        let bitmap = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: bitmap)
        guard let folder = ProcessInfo.processInfo.environment["PENGUIN_RENDER_DIR"] else { return }
        let png = try #require(bitmap.representation(using: .png, properties: [:]))
        try png.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(name).png"))
    }

    @Test func theWelcomeTheAddressAndThePasswordPagesDraw() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let pick = try await mail.welcome()
        try render(PickView(page: pick, tile: { _ in }, byHand: { _ in }), named: "welcome")
        let setup = AccountSetup(mail: mail)
        defer { setup.close() }
        await setup.start(.pick)
        try render(AddAccountSheet(setup: setup), named: "pick-sheet", size: AddAccountSheet.size)
        await setup.start(.tile(.icloud))
        try render(AddressPage(setup: setup), named: "address")
        setup.address = "dana@icloud.com"
        await setup.look()
        guard case .password(let page) = setup.page else {
            Issue.record("iCloud's page: \(setup.page)")
            return
        }
        setup.password = "abcd-efgh-ijkl-mnop"
        try render(PasswordPage(setup: setup, page: page), named: "password")
    }

    @Test func theJmapPagesDraw() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let setup = AccountSetup(mail: mail)
        defer { setup.close() }
        // The demo asks no server whether it takes the browser sign-in.
        setup.browserOfferAsk = { _ in "Sign in on Fastmail's own page instead of making a token." }
        let (ends, end) = AsyncStream<BrowserResult>.makeStream()
        setup.jmapBrowserRun = { _, _ in
            for await ended in ends { return ended }
            return nil
        }
        defer { end.yield(.nothing) }
        await setup.start(.tile(.fastmail))
        setup.address = "dana@fastmail.com"
        await setup.look()
        guard case .password(let page) = setup.page else {
            Issue.record("Fastmail's page: \(setup.page)")
            return
        }
        let tall = CGSize(width: 560, height: 700)
        let limit = ContinuousClock.now + .seconds(10)
        while !setup.canSignInWithBrowser, ContinuousClock.now < limit {
            try await Task.sleep(for: .milliseconds(10))
        }
        try render(PasswordPage(setup: setup, page: page), named: "jmap-browser", size: tall)
        setup.openToken()
        try render(PasswordPage(setup: setup, page: page), named: "jmap-token", size: tall)
        let run = Task { await setup.signInWithBrowser() }
        while ContinuousClock.now < limit {
            if case .browser = setup.page { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        setup.cancelBrowser()
        if case .browser(let waiting) = setup.page {
            try render(BrowserPage(setup: setup, page: waiting) {}, named: "jmap-canceling")
        }
        end.yield(.nothing)
        await run.value
        await setup.useImapInstead()
        if case .password(let imap) = setup.page {
            try render(PasswordPage(setup: setup, page: imap), named: "imap-pop3", size: tall)
        }
    }

    @Test func theServerSettingsAndTheExchangePagesDraw() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let setup = AccountSetup(mail: mail)
        defer { setup.close() }
        await setup.start(.tile(.other))
        setup.address = "dana@example.org"
        await setup.enterServerSettings()
        await setup.choose(protocol: .pop3)
        try render(ServerSettingsPage(setup: setup), named: "servers")
        let exchange = AccountSetup(mail: mail)
        defer { exchange.close() }
        await exchange.start(.byHand(.exchange))
        exchange.exchange.email = "dana@example.org"
        await exchange.exchangeChanged()
        try render(ExchangePage(setup: exchange), named: "exchange")
    }

    @Test func theBrowserRoutesAppPasswordAndOwnProjectPagesDraw() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let setup = AccountSetup(mail: mail)
        defer { setup.close() }
        await setup.start(.pick)
        await setup.chooseProvider(.google)
        if case .routes(let page) = setup.page {
            try render(RoutesPage(setup: setup, page: page), named: "routes")
        }
        await setup.choose(route: .appPassword)
        try render(AppPasswordPage(setup: setup), named: "app-password")
        try render(
            VStack(spacing: 14) {
                AppPasswordAgainLine()
                AppPasswordHelp(anotherWay: nil, expanded: true)
                AppPasswordHelp(anotherWay: {}, expanded: true)
            }.padding(24),
            named: "app-password-help", size: CGSize(width: 560, height: 420))
        // Use another way to sign in is Back: to the routes it came from.
        setup.back()
        guard case .routes = setup.page else {
            Issue.record("another way leads back to the routes: \(setup.page)")
            return
        }
        let other = AccountSetup(mail: mail)
        defer { other.close() }
        await other.start(.browser(.microsoft, address: nil))
        if case .browser(let page) = other.page {
            try render(BrowserPage(setup: other, page: page) {}, named: "browser")
        }
        let own = AccountSetup(mail: mail)
        defer { own.close() }
        await own.start(.ownProject(address: "dana@gmail.com"))
        for step in [OwnStepKind.intro, .apis, .file, .warning] {
            await own.ownGo(step)
            if case .own(let page) = own.page {
                try render(
                    OwnProjectPage(setup: own, page: page, chooseFile: { nil }), named: "own-\(page.step)")
            }
        }
    }

    @Test func theCertificateReviewDraws() throws {
        let review = CertificateReview(
            pin: "ab12",
            heading: "Trust the certificate from imap.example.com?",
            body: "The system does not trust it: it was signed by the server itself.",
            rows: [
                CertificateRow(label: "Why it was refused", value: "Unknown issuer", fingerprint: false),
                CertificateRow(
                    label: "Fingerprint (SHA-256)",
                    value: "3A 7F C1 90 11 5D 0B 2E 8C 44 91 AA 6E 03 B7 1F", fingerprint: true),
                CertificateRow(label: "Issued by", value: "imap.example.com", fingerprint: false),
            ])
        let question = CertificateQuestion(review: review) { _ in }
        try render(CertificateSheet(question: question), named: "certificate", size: CGSize(width: 460, height: 380))
    }

    @Test func theSwitchSheetDraws() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        var account: AccountRow?
        for _ in 0..<1000 where account == nil {
            account = try await mail.accounts().first { $0.canSwitchToJmap }
            try await Task.sleep(for: .milliseconds(10))
        }
        let found = try #require(account)
        let opened = await SwitchToJmap.open(mail: mail, account: found.id)
        let sheet = try #require(opened)
        defer { sheet.close() }
        await sheet.load()
        sheet.secret = "fmu1-token"
        await sheet.switchNow()
        try render(SwitchToJmapSheet(sheet: sheet) {}, named: "switch", size: CGSize(width: 480, height: 640))
    }

    @Test func theHideMyEmailSheetDraws() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let sheet = HideMyEmail(mail: mail)
        defer { sheet.close() }
        await sheet.load()
        try render(HideMyEmailSheet(sheet: sheet) {}, named: "hide-form", size: CGSize(width: 520, height: 560))
        sheet.note = "Rail pass"
        await sheet.create()
        try render(HideMyEmailSheet(sheet: sheet) {}, named: "hide-created", size: CGSize(width: 520, height: 560))
        sheet.showList()
        sheet.toast = "Address copied"
        try render(HideMyEmailSheet(sheet: sheet) {}, named: "hide-list", size: CGSize(width: 520, height: 560))
    }

    @Test func theSharedMailboxSheetDraws() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let owner = try #require(try await mail.accounts().first { $0.email.contains("outlook") })
        let opened = await SharedMailbox.open(mail: mail, owner: owner.id)
        let sheet = try #require(opened)
        defer { sheet.close() }
        await sheet.load()
        sheet.address = "shared@contoso.com"
        await sheet.add()
        try render(SharedMailboxSheet(sheet: sheet) {}, named: "shared", size: CGSize(width: 460, height: 260))
    }
}
