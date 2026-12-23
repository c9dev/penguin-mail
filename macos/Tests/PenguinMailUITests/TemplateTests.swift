import Foundation
import PenguinMailFFI
import PenguinMailTestSupport
import Testing

@testable import PenguinMailModel
@testable import PenguinMailUI

/// Templates in the composer, with Rust's answers put in by hand.
@Suite(.serialized, .takesTurns) @MainActor
struct TemplateTests {
    func opened(html: String = "<p>Hello</p>") async throws -> (PenguinMail, ComposeModel) {
        let mail = try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
        var draft = try await mail.blank(account: nil)
        draft.html = html
        let model = ComposeModel(mail: mail, draft: draft)
        model.autosaveDelay = .seconds(600)
        return (mail, model)
    }

    @Test func choosingATemplateFillsItIntoTheBody() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        var asked: DraftData?
        model.templateInserter = { draft, _ in
            asked = draft
            var back = draft
            back.html = "<p>Thanks, Ann.</p>"
            back.subject = "Lunch with Ann"
            return back
        }
        await model.insertTemplate(7)
        // Rust fills into an empty body, so the writer's words stay put.
        #expect(asked?.html == "")
        #expect(model.body.string.contains("Hello"))
        #expect(model.body.string.contains("Thanks, Ann."))
        #expect(model.subject == "Lunch with Ann", "a template's subject goes to a message with none")
        model.subject = "Mine"
        await model.insertTemplate(7)
        #expect(model.subject == "Mine")
    }

    @Test func saveAsTemplateNeedsAName() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        var kept: [String] = []
        model.templateSaver = { _, name in
            kept.append(name)
            return SavedTemplate(template: ComposerTemplate(id: 1, name: name), said: "Template saved")
        }
        model.beginSavingTemplate()
        #expect(model.savingTemplate)
        model.templateName = "   "
        await model.saveTemplate()
        #expect(model.templateProblem == "Give the template a name", "Rust's words stand under the field")
        #expect(model.savingTemplate && kept.isEmpty)
        model.templateName = "Thanks"
        await model.saveTemplate()
        #expect(kept == ["Thanks"])
        #expect(!model.savingTemplate)
        #expect(model.notice == "Template saved")
    }

    @Test func aClosedComposerDropsALateTemplate() async throws {
        let (mail, model) = try await opened()
        defer { mail.close() }
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.templateInserter = { draft, _ in
            for await _ in gate { break }
            var back = draft
            back.html = "<p>Late words</p>"
            return back
        }
        let inserting = Task { await model.insertTemplate(1) }
        await Task.yield()
        model.stop()
        release.yield()
        await inserting.value
        #expect(!model.body.string.contains("Late words"), "a closed window changes nothing")
    }

    @Test func aClosedSaveSheetDropsItsAnswer() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        let (gate, release) = AsyncStream<Void>.makeStream()
        model.templateSaver = { _, name in
            for await _ in gate { break }
            return SavedTemplate(template: ComposerTemplate(id: 1, name: name), said: "Template saved")
        }
        model.beginSavingTemplate()
        model.templateName = "Thanks"
        let saving = Task { await model.saveTemplate() }
        await Task.yield()
        model.cancelSavingTemplate()
        release.yield()
        await saving.value
        #expect(model.notice == nil, "nobody is told of a sheet that was closed")
        #expect(!model.savingTemplate)
    }

    @Test func aTemplateThatCouldNotBeKeptSaysWhy() async throws {
        let (mail, model) = try await opened()
        defer { model.stop(); mail.close() }
        struct Refused: Error {}
        model.templateSaver = { _, _ in throw Refused() }
        model.beginSavingTemplate()
        model.templateName = "Thanks"
        await model.saveTemplate()
        #expect(model.templateProblem?.hasPrefix("Template not saved:") == true)
        #expect(model.savingTemplate, "the sheet stays for another try")
    }
}
