import AppKit
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The report that follows a key or certificate import.
@Suite(.serialized, .takesTurns) @MainActor
struct KeyImportSheetTests {
    func lines(_ count: Int) -> [ImportLineData] {
        (0..<count).map {
            ImportLineData(
                title: "Person \($0)", subtitle: "person\($0)@example.test",
                status: $0 == 0 ? "New, with secret key" : "Already here")
        }
    }

    @Test func theReportRenders() async throws {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = try #require(await KeyImportModel.open(mail: mail, kind: .openPgp))
        let pictures = ThreadRowRenderTests()
        let reports = [
            ImportReportData(
                heading: "Certificate Not Imported",
                body: "That passphrase does not open this file.", lines: [], more: nil,
                retry: true, changed: false),
            ImportReportData(
                heading: "9 Keys Imported",
                body: "You can encrypt to these people and check their signatures.",
                lines: lines(6), more: "And 3 more", retry: false, changed: true),
        ]
        for (index, report) in reports.enumerated() {
            for dark in [false, true] {
                let drawn = try pictures.render(
                    KeyImportSheet(model: model, report: report).background(Color(nsColor: .windowBackgroundColor)),
                    named: "key-import-\(index)-\(dark ? "dark" : "light")", dark: dark,
                    size: CGSize(width: 440, height: index == 0 ? 180 : 480))
                #expect(drawn > 500, "the report draws: \(drawn) inked pixels")
            }
        }
    }
}
