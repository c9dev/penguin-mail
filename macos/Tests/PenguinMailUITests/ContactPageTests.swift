import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// A person's page, on a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct ContactPageTests {
    func demo() throws -> PenguinMail {
        try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
    }

    func opened(_ mail: PenguinMail) async throws -> ContactsModel {
        let model = ContactsModel(mail: mail)
        await model.open()
        try await until("the people") { model.list?.rows.isEmpty == false }
        return model
    }

    /// The page of the person named `name`, once its mail and key lines
    /// came.
    func page(of name: String, _ model: ContactsModel, key: Bool = true) async throws -> PersonPageData {
        let row = try #require(model.list?.rows.first { $0.name.hasPrefix(name) })
        model.select(row.id)
        try await until("\(name)'s page") {
            if case .person(let page) = model.page { return page.name == row.name && !page.mailPending && !(key && page.keyPending) }
            return false
        }
        guard case .person(let page) = model.page else { throw CancellationError() }
        return page
    }

    /// The first person whose page holds a line that `wanted` takes.
    func personWith(_ model: ContactsModel, _ wanted: (ContactLinkData) -> Bool) async throws
        -> (PersonPageData, ContactLinkData)
    {
        for row in model.list?.rows ?? [] {
            let page = try await self.page(of: row.name, model, key: false)
            for line in page.sections.flatMap(\.lines) {
                if let link = line.link, wanted(link) { return (page, link) }
            }
        }
        Issue.record("no demo person has such a line")
        throw CancellationError()
    }

    @Test func thePageDrawsRustsSectionsInOrder() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let page = try await page(of: "Priya", model)
        #expect(page.name == "Priya Raman")
        #expect(!page.sections.isEmpty)
        #expect(page.sections.allSatisfy { !$0.title.isEmpty && !$0.lines.isEmpty })
        // The view walks the sections as Rust sent them.
        let drawn = PersonPage(page: page, model: model, palette: []).sectionTitles
        #expect(drawn == page.sections.map(\.title))
    }

    @Test func anAddressLineStartsAMessage() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        var started: (Int64, String)?
        model.write = { started = ($0, $1) }
        model.follow(.write(email: "priya@fernwood.example"), writeFrom: 2)
        #expect(started?.0 == 2 && started?.1 == "priya@fernwood.example")
        let page = try await page(of: "Priya", model)
        started = nil
        model.newMessage(page)
        #expect(started?.0 == page.actions.writeFrom && started?.1 == page.actions.writeTo)
    }

    @Test func eachPhoneButtonNeedsItsOwnHandler() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let page = try await page(of: "Priya", model)
        let lines = page.sections.flatMap(\.lines)
        let line = try #require(lines.first { $0.text == "+351 910 000 000" })
        #expect(model.phoneActions(for: line).isEmpty)
        var opened: [URL] = []
        model.openPhone = { url, _ in opened.append(url) }
        for scheme in ["sms", "tg", "whatsapp", "tel"] {
            model.canOpenPhone = { $0.scheme == scheme }
            let actions = model.phoneActions(for: line)
            #expect(actions.count == 1)
            let action = try #require(actions.first)
            #expect(action.label.contains(line.text))
            model.openPhone(action.url, action.failure)
        }
        #expect(opened.map(\.absoluteString) == [
            "sms:+351910000000", "tg://resolve?phone=351910000000",
            "whatsapp://send?phone=351910000000", "tel:+351910000000",
        ])
        var probes: [String] = []
        model.canOpenPhone = { probes.append($0.absoluteString); return true }
        let actions = model.phoneActions(for: line)
        #expect(probes == ["sms:", "tg:", "whatsapp:", "tel:"])
        #expect(actions.map(\.url) == opened)
        #expect(actions.compactMap(\.menuItem).count == 3)
        #expect(actions.last?.menuItem == nil)
        model.canOpenPhone = { $0.scheme == "tg" || $0.scheme == "whatsapp" }
        let other = try #require(lines.first { $0.text == "+1 555 0142" })
        #expect(model.phoneActions(for: other).map { $0.url.absoluteString } == [
            "tg://resolve?phone=15550142", "whatsapp://send?phone=15550142",
        ])
        #expect(lines.filter { $0.icon != .phone }.allSatisfy { $0.phoneActions.isEmpty })
    }

    @Test func aPhoneLineOffersButtonsOnThePersonPageButNotOnTheMergeCard() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let page = try await page(of: "Priya", model)
        let line = try #require(page.sections.flatMap(\.lines).first { $0.icon == .phone })
        let card = ContactCardData(
            title: "Keeps", name: page.name, sub: nil, accounts: page.accounts,
            face: page.face, lines: [line])
        var schemes = Set<String>()
        model.canOpenPhone = { url in
            schemes.insert(url.scheme ?? "")
            return true
        }
        let pictures = ThreadRowRenderTests()
        let size = CGSize(width: 480, height: 200)
        _ = try pictures.render(
            ContactCard(card: card, model: model, palette: []),
            named: "contacts-keeps-phone", dark: false, size: size)
        #expect(schemes.isEmpty)
        _ = try pictures.render(
            PageSection(section: ContactSectionData(title: "Reach", lines: [line]), model: model,
                writeFrom: page.actions.writeFrom),
            named: "contacts-reach-phone", dark: false, size: size)
        #expect(schemes == ["sms", "tg", "whatsapp", "tel"])
    }

    @Test func aWebsiteOpensInTheBrowser() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        var opened: String?
        model.openURL = { opened = $0 }
        model.follow(.web(uri: "https://example.org/"), writeFrom: 1)
        #expect(opened == "https://example.org/")
    }

    @Test func aMailLineOpensTheConversation() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        var shown: ThreadKey?
        model.openMail = { shown = $0 }
        let (_, link) = try await personWith(model) { if case .thread = $0 { true } else { false } }
        model.follow(link, writeFrom: 1)
        guard case .thread(let account, let thread) = link else { return }
        #expect(shown == ThreadKey(account: account, threadId: thread, messageId: nil))
    }

    @Test func anotherConversationSearchesMail() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        var query: String?
        model.searchMail = { query = $0 }
        let (_, link) = try await personWith(model) { if case .search = $0 { true } else { false } }
        model.follow(link, writeFrom: 1)
        guard case .search(let emails) = link else { return }
        #expect(query == mail.contactsMailQuery(emails: emails))
        #expect(query?.contains("from:\"\(emails[0])\"") == true)
    }

    @Test func allTheirMailSearchesTheirAddresses() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        var query: String?
        model.searchMail = { query = $0 }
        let page = try await page(of: "Priya", model)
        model.allTheirMail(page)
        let want = page.actions.allMail.map { "from:\"\($0)\" OR to:\"\($0)\"" }.joined(separator: " OR ")
        #expect(query == want)
        #expect(page.actions.allMail.count >= 2, "Priya has an address in each account")
    }

    @Test func theKeyLineAndTheImagesSwitchComeLater() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let done = try await page(of: "Priya", model)
        #expect(!done.keyPending && !done.mailPending)
        // The page before its reads draws a spinner for the key and keeps
        // the switch from being turned.
        let waiting = PersonPageData(
            name: done.name, email: done.email, accounts: done.accounts, face: done.face,
            actions: done.actions, hint: done.hint, sections: done.sections, mailPending: true,
            keyPending: true, local: done.local)
        model.heard(page: .person(page: waiting))
        guard case .person(let now) = model.page else { Issue.record("no page"); return }
        #expect(now.keyPending && now.mailPending)
        model.canOpenPhone = { _ in true }
        let pictures = ThreadRowRenderTests()
        let drawn = try pictures.render(
            PersonPage(page: waiting, model: model, palette: ["#4f7cac", "#c0623a", "#5b9a6a", "#8a6bb0"]),
            named: "contacts-page-waiting", dark: false, size: CGSize(width: 560, height: 640))
        #expect(drawn > 500, "the waiting page draws: \(drawn) inked pixels")
    }

    @Test func theImagesSwitchAsksRust() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        var asked: Bool?
        model.setImages = { asked = $0 }
        await model.images(true)
        #expect(asked == true)
    }

    @Test func viewPhotoOpensTheLargePicture() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("photo-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("face.png")
        let bitmap = try #require(
            NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: 600, pixelsHigh: 600, bitsPerSample: 8,
                samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                bytesPerRow: 0, bitsPerPixel: 0))
        try #require(bitmap.representation(using: .png, properties: [:])).write(to: file)
        let face = ContactFaceData(file: file.path, initials: "PR", hue: 1)
        let large = await ContactAvatar.read(face.file, size: 420)
        #expect(large.map { max($0.width, $0.height) } == 600, "ImageIO gives the picture at 840 pixels at most")
        let missing = await ContactAvatar.read(folder.appendingPathComponent("none.png").path, size: 32)
        #expect(missing == nil, "a missing file falls back to the initials")
        model.viewingPhoto = face
        #expect(model.viewingPhoto?.file == file.path)
        model.close()
        #expect(model.viewingPhoto == nil, "closing puts the sheet away")
    }

    @Test func aPageForARowSinceLeftDrawsNothing() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { mail.close() }
        let late = try await page(of: "Priya", model)
        model.close()
        #expect(model.page == nil)
        model.heard(page: .person(page: late))
        #expect(model.page == nil, "a closed space draws no page")
    }

    @Test func aPersonRenders() async throws {
        let mail = try demo()
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        try await until("the look") { main.listLook != nil }
        let model = main.contacts
        await model.open()
        try await until("the people") { model.list?.rows.isEmpty == false }
        let page = try await page(of: "Priya", model)
        model.canOpenPhone = { _ in true }
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                PersonPage(page: page, model: model, palette: main.listLook?.palette ?? [])
                    .background(Color(nsColor: .windowBackgroundColor)),
                named: "contacts-person-\(dark ? "dark" : "light")", dark: dark,
                size: CGSize(width: 560, height: 960))
            #expect(drawn > 800, "the page draws: \(drawn) inked pixels")
        }
    }
}
