import AppKit
import PenguinMailFFI
import PenguinMailModel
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
}
