import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The About window, against the demo core, whose words Rust writes.
@Suite(.serialized, .takesTurns) @MainActor
struct AboutTests {
    func aboutOfDemo() async throws -> AboutData {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        defer { mail.close() }
        let model = AboutModel(mail: mail)
        await model.load()
        return try #require(model.about)
    }

    @Test func aboutHasRustsWordsForTheMac() async throws {
        let about = try await aboutOfDemo()
        #expect(about.summary.hasPrefix("Mail and calendar for macOS."), "\(about.summary)")
        #expect(about.links.map(\.title) == ["What's New", "Website", "Donate", "Report a Problem", "License"])
        #expect(about.links.allSatisfy { URL(string: $0.url)?.scheme == "https" })
    }

    @Test func theWindowReadsThePageAgainEachTimeItOpens() async throws {
        var reads = 0
        let model = AboutModel(read: {
            reads += 1
            return AboutData(
                version: "Version \(reads)", developer: "Pivotd", developerUrl: "https://pivotd.com",
                summary: "s", store: nil, keptHere: [], links: [])
        })
        await model.load()
        await model.load()
        #expect(model.about?.version == "Version 2")
    }

    @Test func theWindowDrawsInLightAndDark() async throws {
        let about = try await aboutOfDemo()
        let model = AboutModel(read: { about })
        await model.load()
        let pictures = ThreadRowRenderTests()
        for dark in [false, true] {
            let drawn = try pictures.render(
                AboutView(model: model), named: "about-\(dark ? "dark" : "light")", dark: dark,
                size: CGSize(width: 380, height: 620))
            #expect(drawn > 500, "the window draws: \(drawn) inked pixels")
        }
    }
}
