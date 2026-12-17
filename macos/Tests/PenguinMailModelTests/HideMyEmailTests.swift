import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// The Hide My Email sheet's model on a demo core, whose Gmail account
/// makes plus addresses. Demo cores share the demo's folders, so these
/// take turns.
@Suite(.serialized, .takesTurns) @MainActor
struct HideMyEmailTests {
    func opened() throws -> (HideMyEmail, PenguinMail) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        return (HideMyEmail(mail: mail), mail)
    }

    @Test func theDemoListsItsHiddenAddresses() async throws {
        let (sheet, mail) = try opened()
        defer { sheet.close(); mail.close() }
        await sheet.load()
        let list = try #require(sheet.list)
        #expect(list.rows.isEmpty)
        #expect(!list.accounts.isEmpty)
        #expect(sheet.page == .form, "with nothing yet, the sheet opens on the form")

        sheet.note = "Rail pass"
        await sheet.create()
        guard case .created(let address, let line) = sheet.page else {
            Issue.record("the new address shows: \(sheet.page)")
            return
        }
        #expect(address.contains("+"))
        #expect(line.hasPrefix(tr("It is on your clipboard.")))
        #expect(sheet.list?.rows.first?.address == address, "and the list has it")

        let row = try #require(sheet.list?.rows.first)
        await sheet.set(row, active: false)
        #expect(sheet.list?.rows.first?.active == false)
        #expect(sheet.toast == tr("Mail to this address now goes to the Trash"))
        await sheet.delete(row)
        #expect(sheet.list?.rows.isEmpty == true)
        #expect(sheet.toast == tr("Address deleted"))
    }

    @Test func aClosedHideMyEmailSheetDropsItsList() async throws {
        let (sheet, mail) = try opened()
        defer { mail.close() }
        let loading = Task { await sheet.load() }
        while !sheet.isLoading { await Task.yield() }
        sheet.close()
        await loading.value
        #expect(sheet.list == nil, "a sheet that is gone takes no list")
    }

    @Test func aFailureSaysItsWordsAndKeepsTheForm() async throws {
        let (sheet, mail) = try opened()
        defer { sheet.close(); mail.close() }
        await sheet.load()
        sheet.accountID = 9999
        await sheet.create()
        #expect(sheet.toast?.hasPrefix(tr("Could not create the address: ").replacing("{reason}", with: "")) == true)
        #expect(sheet.page == .form, "the form stays for another try")
    }
}
