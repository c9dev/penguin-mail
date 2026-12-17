import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// The Add Shared Mailbox sheet's model on a demo core, whose Outlook
/// account is the Microsoft one and which cannot sign anyone in. Demo cores
/// share the demo's folders, so these take turns.
@Suite(.serialized, .takesTurns) @MainActor
struct SharedMailboxTests {
    func opened() async throws -> (SharedMailbox, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let owner = try #require(try await mail.accounts().first { $0.email.contains("outlook") })
        let sheet = try #require(await SharedMailbox.open(mail: mail, owner: owner.id))
        await sheet.load()
        return (sheet, mail)
    }

    @Test func theSheetNamesItsOwnerAndRefusesADemoSignIn() async throws {
        let (sheet, mail) = try await opened()
        defer { sheet.close(); mail.close() }
        #expect(sheet.description.contains("dana.reyes@outlook.com"))
        #expect(!sheet.canAdd, "nothing is typed")
        sheet.address = "shared@contoso.com"
        #expect(sheet.canAdd)
        await sheet.add()
        #expect(sheet.status == "Demo mode cannot add real accounts.", "the error stays in place")
        #expect(sheet.phase == .typing, "and the field is back for another try")
        #expect(sheet.address == "shared@contoso.com")
    }

    @Test func aTypedAddressThatIsNotOneIsRefusedInRustsWords() async throws {
        let (sheet, mail) = try await opened()
        defer { sheet.close(); mail.close() }
        sheet.address = "shared"
        await sheet.add()
        #expect(sheet.status == "Type the whole address, such as dana@example.com.")
        #expect(sheet.phase == .typing)
    }

    @Test func aClosedSharedMailboxSheetDropsItsAnswer() async throws {
        let (sheet, mail) = try await opened()
        defer { mail.close() }
        var added = 0
        sheet.added = { added += 1 }
        sheet.address = "shared@contoso.com"
        let running = Task { await sheet.add() }
        while sheet.phase != .waiting { await Task.yield() }
        sheet.close()
        await running.value
        #expect(sheet.status == nil || sheet.status == tr("Finish signing in with Microsoft, then return here."),
            "the refusal goes unsaid in a sheet that is gone")
        #expect(added == 0)
    }
}
