import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel

/// Skills and Other AI Apps, with the answers held in the backend so no
/// test starts a socket or touches the person's folders.
@Suite(.serialized, .takesTurns) @MainActor
struct AIOutsideTests {
    func skill(_ id: String, on: Bool = false, network: Bool? = nil) -> SkillRowData {
        SkillRowData(
            id: id, name: id, line: "Penguin Mail: Does a thing", enabled: on, useName: "Use the skill \(id)",
            network: network.map { SkillNetworkData(title: "Allow Network", line: "Scripts may reach the internet", allowed: $0) })
    }

    func skills(_ rows: [SkillRowData], warning: AiNoteData? = nil) -> SkillsData {
        SkillsData(
            title: "Skills", countLine: "\(rows.count) skills", aboutTitle: "About Skills", aboutLine: "",
            openLabel: "Open Folder", openTooltip: "Show the skills folder", off: nil, warning: warning, empty: nil, rows: rows)
    }

    func outside(available: Bool = true, on: Bool = false, json: String = "{\"mcpServers\":{}}") -> OutsideData {
        OutsideData(
            title: "Other AI Apps", description: "", switchTitle: "Let Other AI Apps Use Penguin Mail",
            switchLine: available ? "They act as you, with no question asked first" : "Not available on this computer",
            available: available, on: on && available, settingsTitle: "Settings for the App",
            settingsJson: available ? json : "", copyLabel: "Copy Settings", copiedLine: "Settings copied")
    }

    final class Script {
        var rows = [SkillRowData]()
        var warning: AiNoteData?
        var outside: OutsideData
        var sets: [Bool] = []
        var folder = "/tmp/skills"
        var folderFails: String?
        init(outside: OutsideData) { self.outside = outside }
    }

    func model(_ script: Script, available: Bool = true) -> AIOutsideModel {
        let model = AIOutsideModel()
        model.backend = AIOutsideBackend(
            skills: { self.skills(script.rows, warning: script.warning) },
            enable: { id, on in
                script.rows = script.rows.map { $0.id == id ? self.skill(id, on: on, network: $0.network?.allowed) : $0 }
                return self.skills(script.rows, warning: script.warning)
            },
            network: { id, on in
                script.rows = script.rows.map { $0.id == id ? self.skill(id, on: $0.enabled, network: on) : $0 }
                return self.skills(script.rows, warning: script.warning)
            },
            openFolder: {
                if let why = script.folderFails { throw FfiError.Failed(reason: why) }
                return script.folder
            },
            outside: { script.outside },
            setOutside: { on in
                script.sets.append(on)
                script.outside = self.outside(available: script.outside.available, on: on)
                return script.outside
            })
        return model
    }

    @Test func aSkillIsOffUntilTurnedOn() async throws {
        let script = Script(outside: outside())
        script.rows = [skill("notes"), skill("pdf", network: false)]
        let model = model(script)
        await model.load()
        #expect(model.skills?.rows.allSatisfy { !$0.enabled } == true)
        await model.enable("notes", true)
        #expect(model.skills?.rows.first { $0.id == "notes" }?.enabled == true)
        #expect(model.skills?.rows.first { $0.id == "pdf" }?.enabled == false)
        await model.allowNetwork("pdf", true)
        #expect(model.skills?.rows.first { $0.id == "pdf" }?.network?.allowed == true)
        #expect(model.skills?.rows.first { $0.id == "notes" }?.network == nil, "no scripts, no Allow Network")
    }

    @Test func theGroupSaysScriptsAreUnavailableOnAMac() async throws {
        let script = Script(outside: outside())
        script.warning = AiNoteData(
            title: "Scripts Cannot Run",
            line: "Skill scripts run in a sandbox, which Penguin Mail cannot make on a Mac yet. A skill's instructions still work.")
        script.rows = [skill("pdf")]
        let model = model(script)
        await model.load()
        #expect(model.skills?.warning?.line.contains("on a Mac") == true)
        #expect(model.skills?.rows[0].network == nil, "no sandbox, no Allow Network")
    }

    @Test func openFolderRevealsTheFolder() async throws {
        let script = Script(outside: outside())
        let model = model(script)
        var shown: [URL] = []
        model.reveal = { shown.append($0) }
        await model.openFolder()
        #expect(shown == [URL(fileURLWithPath: "/tmp/skills", isDirectory: true)])
        script.folderFails = "Could not make the skills folder: permission denied"
        await model.openFolder()
        #expect(shown.count == 1)
        #expect(model.folderProblem == "Could not make the skills folder: permission denied")
    }

    @Test func theSettingsTextShowsOnlyWhileOn() async throws {
        let script = Script(outside: outside())
        let model = model(script)
        await model.load()
        #expect(!model.showsSettings, "off")
        await model.setOutside(true)
        #expect(script.sets == [true])
        #expect(model.showsSettings)
        await model.setOutside(false)
        #expect(!model.showsSettings)
    }

    @Test func copyPutsTheSettingsOnThePasteboard() async throws {
        let script = Script(outside: outside(on: true))
        let model = model(script)
        var copied: [String] = []
        var said: [String] = []
        model.copy = { copied.append($0) }
        model.announce = { said.append($0) }
        await model.load()
        model.copySettings()
        #expect(copied == ["{\"mcpServers\":{}}"])
        #expect(said == ["Settings copied"])
    }

    @Test func anUnavailableSwitchIsDisabledWithItsReason() async throws {
        let script = Script(outside: outside(available: false))
        let model = model(script)
        await model.load()
        #expect(model.outside?.available == false)
        #expect(model.outside?.switchLine == "Not available on this computer")
        await model.setOutside(true)
        #expect(script.sets.isEmpty, "the switch cannot be turned on here")
        model.copySettings()
        #expect(!model.showsSettings)
    }

    @Test func theRealSwitchOpensAndClosesTheSocketThroughTheCore() async throws {
        // The socket lives in a folder of this test's own, not the person's.
        let folder = "/tmp/pm-swift-\(getpid())"
        try FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
        let was = getenv("TMPDIR").map { String(cString: $0) }
        setenv("TMPDIR", folder, 1)
        defer {
            if let was { setenv("TMPDIR", was, 1) } else { unsetenv("TMPDIR") }
            try? FileManager.default.removeItem(atPath: folder)
        }
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        let settings = try #require(await SettingsModel.open(mail: mail))
        defer { settings.close(); mail.close() }
        await settings.load(.ai)
        let outside = try #require(settings.ai.outside.outside)
        guard outside.available else { return }
        #expect(outside.settingsJson.contains("--mcp"))
        await settings.ai.outside.setOutside(true)
        #expect(settings.ai.outside.outside?.on == true)
        await settings.ai.outside.setOutside(false)
        #expect(settings.ai.outside.outside?.on == false)
    }
}
