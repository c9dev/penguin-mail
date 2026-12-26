import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The Signing and Encryption group of Settings > Writing.
@Suite(.serialized, .takesTurns) @MainActor
struct ProtectionGroupTests {
    func data(keys: String? = "gpg holds a key for dana@example.test.", certificates: String? = nil)
        -> ProtectionSettingsData
    {
        ProtectionSettingsData(
            groups: [
                PaneGroup(
                    title: nil, description: nil,
                    rows: [
                        .switch(key: "sign-by-default", title: "Sign My Messages by Default", line: "New messages open with Sign turned on", on: false, enabled: true),
                        .switch(key: "encrypt-when-possible", title: "Encrypt When I Can", line: nil, on: true, enabled: true),
                    ])
            ],
            description: "Penguin Mail signs and encrypts through gpg and gpgsm, which hold your keys and ask for your passphrase themselves.",
            keys: keys, certificates: certificates)
    }

    @Test func theGroupDrawsBothRowsAndSwitches() {
        let both = data(certificates: "gpgsm holds no certificate for any of the addresses you send from.")
        let lines = ProtectionLines.of(both)
        #expect(lines.map(\.title) == ["Your OpenPGP Keys", "Your S/MIME Certificates"])
        #expect(lines.map(\.line) == [
            "gpg holds a key for dana@example.test.",
            "gpgsm holds no certificate for any of the addresses you send from.",
        ])
        #expect(lines.map(\.kind) == [.openPgp, .smime])
    }

    @Test func onlyTheProgramThatExistsHasARow() {
        #expect(ProtectionLines.of(data(keys: "gpg holds a key.")).map(\.kind) == [.openPgp])
        #expect(ProtectionLines.of(data(keys: nil, certificates: "gpgsm holds one.")).map(\.kind) == [.smime])
    }

    @Test func theImportButtonsHaveTheirNames() {
        let lines = ProtectionLines.of(data(certificates: "x"))
        #expect(lines.map(\.buttonName) == ["Import OpenPGP Keys", "Import S/MIME Certificates"])
    }

    @Test func theGroupRenders() throws {
        let pictures = ThreadRowRenderTests()
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = ProtectionModel(mail: mail)
        let shown = data(certificates: "gpgsm holds a certificate for dana@example.test.")
        for dark in [false, true] {
            let drawn = try pictures.render(
                Form { ProtectionRows(data: shown, importing: false, setSwitch: { _, _ in }, importKeys: { _ in }) }
                    .formStyle(.grouped)
                    .background(Color(nsColor: .windowBackgroundColor)),
                named: "protection-\(dark ? "dark" : "light")", dark: dark,
                size: CGSize(width: 560, height: 360))
            #expect(drawn > 500, "the group draws: \(drawn) inked pixels")
        }
        _ = model
    }
}
