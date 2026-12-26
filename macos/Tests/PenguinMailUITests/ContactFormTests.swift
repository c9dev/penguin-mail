import AppKit
import ImageIO
import PenguinMailFFI
import PenguinMailModel
import PenguinMailTestSupport
import SwiftUI
import Testing
import UniformTypeIdentifiers

@testable import PenguinMailModel
@testable import PenguinMailUI

/// The contact form and the photo, on a demo core.
@Suite(.serialized, .takesTurns) @MainActor
struct ContactFormTests {
    func demo() throws -> PenguinMail {
        try PenguinMail.openOnOwnThread(demo: true, listener: Deaf())
    }

    func opened(_ mail: PenguinMail) async throws -> ContactsModel {
        let model = ContactsModel(mail: mail)
        await model.open()
        try await until("the people") { model.list?.rows.count == 12 && model.sidebar != nil }
        return model
    }

    func rows(_ model: ContactsModel) -> Int { model.list?.rows.count ?? 0 }

    /// A new contact's form, once Rust opened it.
    func newForm(_ model: ContactsModel) async throws -> ContactFormModel {
        model.beginNew()
        try await until("the new form") { model.form?.isNew == true }
        return try #require(model.form)
    }

    /// Priya's form, opened from her page.
    func editForm(_ model: ContactsModel) async throws -> ContactFormModel {
        let row = try #require(model.list?.rows.first { $0.name.hasPrefix("Priya") })
        model.select(row.id)
        try await until("her page") {
            if case .person(let page) = model.page { return page.name == row.name && model.list?.selected == row.id }
            return false
        }
        guard case .person(let page) = model.page else { throw CancellationError() }
        model.edit(page.actions.edit)
        try await until("her form") { model.form?.isNew == false }
        return try #require(model.form)
    }

    /// A PNG of `width` by `height` in a temporary folder.
    func picture(_ width: Int, _ height: Int, gray: Bool = false) throws -> URL {
        let space = gray ? CGColorSpaceCreateDeviceGray() : CGColorSpace(name: CGColorSpace.sRGB)!
        let context = try #require(
            CGContext(
                data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                space: space,
                bitmapInfo: gray ? CGImageAlphaInfo.none.rawValue : CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(gray ? CGColor(gray: 0.4, alpha: 1) : CGColor(red: 0.2, green: 0.5, blue: 0.8, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        context.setFillColor(CGColor(red: 0.9, green: 0.3, blue: 0.2, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width / 3, height: height / 3))
        let image = try #require(context.makeImage())
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("photo-\(UUID().uuidString).png")
        let out = try #require(CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil))
        CGImageDestinationAddImage(out, image, nil)
        #expect(CGImageDestinationFinalize(out))
        return url
    }

    /// SwiftUI may read or write a removed row's field once more.
    @Test func aRowThatIsGoneReadsEmptyAndTakesNothing() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let form = try await newForm(model)
        for kind in form.data.sections.map(\.kind) {
            while form.count(kind) > 0 { form.remove(kind, row: 0) }
            form.add(kind)
            form.remove(kind, row: 0)
            form.remove(kind, row: 0)
            for part in [0, 1, 9] {
                form.set("late", kind, row: 0, part: part)
                #expect(form.text(kind, row: 0, part: part) == "")
            }
            #expect(form.count(kind) == 0)
        }
        form.add(.addresses)
        #expect(form.text(.addresses, row: 0, part: 7) == "")
    }

    /// The last row goes by its button while its field has the cursor, in a
    /// window, as a person does it.
    @Test func removingTheLastRowWhileItIsTypedInKeepsTheForm() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let form = try await newForm(model)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 640, height: 900), styleMask: [.titled],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let sections = form.data.sections
        window.contentViewController = NSHostingController(
            rootView: VStack { ForEach(sections.indices, id: \.self) { FormRows(form: form, section: sections[$0]) } })
        window.layoutIfNeeded()
        func fields(_ view: NSView) -> [NSTextField] {
            (view as? NSTextField).map { [$0] } ?? view.subviews.flatMap(fields)
        }
        for section in sections {
            let before = fields(try #require(window.contentView)).filter(\.isEditable).count
            form.add(section.kind)
            let row = form.count(section.kind) - 1
            try await until("the new row") {
                window.layoutIfNeeded()
                return fields(window.contentView!).filter(\.isEditable).count > before
            }
            form.set("typed here", section.kind, row: row)
            try await until("the words in a field") {
                window.layoutIfNeeded()
                return fields(window.contentView!).contains { $0.stringValue == "typed here" }
            }
            let field = try #require(fields(window.contentView!).first { $0.stringValue == "typed here" })
            #expect(window.makeFirstResponder(field))
            (window.firstResponder as? NSTextView)?.insertText(
                " and more", replacementRange: NSRange(location: 10, length: 0))
            form.remove(section.kind, row: row)
            try await until("the row to go") {
                window.layoutIfNeeded()
                return fields(window.contentView!).filter(\.isEditable).count == before
            }
            #expect(form.count(section.kind) == row)
        }
    }

    @Test func theFormDrawsRustsSectionsAndLabels() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let form = try await newForm(model)
        let kinds = form.data.sections.map(\.kind)
        #expect(kinds.first == .emails)
        #expect(kinds.contains(.addresses) && kinds.contains(.dates) && kinds.contains(.custom))
        let emails = try #require(form.data.sections.first { $0.kind == .emails })
        #expect(emails.add == "Add email")
        #expect(emails.first == "Email" && emails.labels == ["Other email"])
        // A new contact opens with the blank row Rust asks for.
        #expect(form.count(.emails) == 1 && form.text(.emails, row: 0) == "")
        #expect(form.count(.phones) == 1)
        #expect(form.count(.addresses) == 0)
        #expect(form.data.targets.count == 5)
    }

    @Test func addingAndRemovingARowKeepsTheOthers() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let form = try await newForm(model)
        form.set("one", .phones, row: 0)
        form.add(.phones)
        form.set("two", .phones, row: 1)
        form.add(.phones)
        form.set("three", .phones, row: 2)
        form.remove(.phones, row: 1)
        #expect(form.count(.phones) == 2)
        #expect(form.text(.phones, row: 0) == "one" && form.text(.phones, row: 1) == "three")
        // A labeled row keeps its label and its value apart.
        form.add(.custom)
        form.set("Badge", .custom, row: 0, part: 0)
        form.set("A-17", .custom, row: 0, part: 1)
        #expect(form.values.custom == [ContactFieldData(label: "Badge", value: "A-17")])
    }

    @Test func anAddressTakesSevenParts() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let form = try await newForm(model)
        form.add(.addresses)
        #expect(form.values.addresses[0].count == 7)
        let section = try #require(form.data.sections.first { $0.kind == .addresses })
        #expect(section.labels.count == 7 && section.shape == .address)
        for part in 0..<7 { form.set("p\(part)", .addresses, row: 0, part: part) }
        #expect(form.values.addresses[0] == (0..<7).map { "p\($0)" })
        #expect(form.text(.addresses, row: 0, part: 5) == "p5")
    }

    @Test func saveSendsTheValuesAndShowsRustsError() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let form = try await newForm(model)
        form.values.name = "Nina New"
        form.set("not an address", .emails, row: 0)
        await model.saveForm()
        #expect(form.error == "Enter a valid email address.")
        #expect(model.form === form, "the form stays, with what was typed")
        // Typing again takes the refusal away; a good address saves.
        form.set("nina@example.org", .emails, row: 0)
        #expect(form.error == nil)
        await model.saveForm()
        try await until("the new person") { rows(model) == 13 }
        try await until("the form gone") { model.form == nil }
    }

    @Test func saveStaysOffUntilAFirstChangeOnASavedContact() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let saved = try await editForm(model)
        #expect(!saved.canSave, "nothing changed")
        saved.values.organization = "Penguin Mail"
        #expect(saved.canSave)
        saved.values.organization = saved.data.values.organization
        #expect(!saved.canSave, "back to what it was")
        // A new contact needs a name or an address, as Rust says.
        model.beginNew()
        try await until("the new form") { model.form?.isNew == true }
        let fresh = try #require(model.form)
        #expect(!fresh.canSave)
        fresh.values.name = "Nina"
        #expect(fresh.canSave)
    }

    @Test func leavingADirtyFormShowsRustsQuestion() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let form = try await editForm(model)
        form.values.organization = "Typing"
        // A clean move would not ask; this one holds typing.
        await model.show(list: "vips")
        try await until("the question") { model.question != nil }
        #expect(model.question?.heading == "Discard Contact Changes?")
        #expect(model.list?.listId == "all", "it has not moved")
        await model.answer(discard: false)
        #expect(model.form === form, "Keep Editing keeps the form and its typing")
        #expect(form.values.organization == "Typing")
        await model.show(list: "vips")
        try await until("the question again") { model.question != nil }
        await model.answer(discard: true)
        try await until("the VIPs list") { model.list?.listId == "vips" }
        #expect(model.form == nil)
    }

    @Test func quittingWithTypingInTheFormAsksFirst() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        #expect(await model.mayLeaveForm(), "no form, nothing to lose")
        let form = try await editForm(model)
        #expect(await model.mayLeaveForm(), "nothing typed yet")
        #expect(model.form === form, "and the form stays as it was")
        form.values.organization = "Typing"
        #expect(model.holdsTyping)
        for discard in [false, true] {
            let leaving = Task { await model.mayLeaveForm() }
            try await until("the question") { model.question != nil }
            #expect(await model.mayLeaveForm() == false, "a second quit does not get past the first question")
            await model.answer(discard: discard)
            #expect(await leaving.value == discard)
            #expect((model.form == nil) == discard, "Keep Editing keeps the form")
        }
        #expect(!model.holdsTyping)
    }

    @Test func closingTheSpaceLetsAWaitingQuitGo() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { mail.close() }
        let form = try await editForm(model)
        form.values.organization = "Typing"
        let leaving = Task { await model.mayLeaveForm() }
        try await until("the question") { model.question != nil }
        try await Task.sleep(for: .milliseconds(30))
        model.close()
        #expect(await leaving.value)
    }

    @Test func theCropAsksRustForItsSquare() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let form = try await newForm(model)
        let url = try picture(600, 400)
        defer { try? FileManager.default.removeItem(at: url) }
        await form.pick(url)
        let crop = try #require(form.crop)
        #expect(crop.image.width == 600 && crop.image.height == 400)
        form.crop?.zoom = 2
        form.crop?.x = 0.25
        form.crop?.y = 0.75
        let square = try #require(form.square())
        let rust = mail.photoSquare(width: 600, height: 400, zoom: 2, x: 0.25, y: 0.75)
        #expect(square == rust, "the square is Rust's")
        #expect(square.side == 200 && square.face == 256)
        let face = try #require(form.cropped())
        #expect(face.width == 256 && face.height == 256, "the face has the size Rust names")
    }

    @Test func aPickedPhotoOpensTheCropAndSendsTheSquare() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let form = try await editForm(model)
        let url = try picture(1500, 1000)
        defer { try? FileManager.default.removeItem(at: url) }
        await form.pick(url)
        let crop = try #require(form.crop, "the crop opens")
        #expect(max(crop.image.width, crop.image.height) == 1024, "shrunk to 1024 a side")
        form.usePhoto()
        #expect(form.crop == nil)
        guard case .replace(let png) = form.photo else { Issue.record("no photo chosen"); return }
        let source = try #require(CGImageSourceCreateWithData(png as CFData, nil))
        let decoded = try #require(CGImageSourceCreateImageAtIndex(source, 0, nil))
        #expect(decoded.width == 256 && decoded.height == 256, "the PNG is 256 by 256")
        #expect(form.canSave)
        await model.saveForm()
        try await until("the face has a photo") {
            if case .person(let page) = model.page { return page.face.file != nil }
            return false
        }
    }

    @Test func removePhotoSendsRemove() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let first = try await editForm(model)
        let url = try picture(400, 400)
        defer { try? FileManager.default.removeItem(at: url) }
        await first.pick(url)
        first.usePhoto()
        await model.saveForm()
        try await until("the photo") {
            if case .person(let page) = model.page { return page.face.file != nil }
            return false
        }
        guard case .person(let page) = model.page else { return }
        model.edit(page.actions.edit)
        try await until("the form again") { model.form?.data.hasPhoto == true }
        let form = try #require(model.form)
        #expect(form.hasPhoto)
        form.removePhoto()
        #expect(form.photo == .remove && !form.hasPhoto)
        #expect(form.canSave)
        await model.saveForm()
        try await until("the photo gone") {
            if case .person(let page) = model.page { return page.face.file == nil }
            return false
        }
    }

    @Test func aTooBigPhotoShowsRustsWords() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let form = try await newForm(model)
        // 36 million pixels is over what Rust opens.
        let url = try picture(6000, 6000, gray: true)
        defer { try? FileManager.default.removeItem(at: url) }
        await form.pick(url)
        #expect(form.crop == nil, "no crop for a photo Rust refuses")
        let words = try #require(form.refusal)
        #expect(words.heading == "Could Not Open Photo")
        #expect(words.body.contains("32 million"))
        #expect(form.photo == .keep)
    }

    @Test func deleteShowsTheDeleteLine() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { model.close(); mail.close() }
        let form = try await editForm(model)
        let line = try #require(form.data.delete)
        #expect(line.hasPrefix("Delete Priya Raman from "))
        model.deleteFormContact()
        try await until("the lane") { model.lane?.words.hasPrefix("Deleted Priya Raman from ") == true }
        let fresh = try await newForm(model)
        #expect(fresh.data.delete == nil, "a new contact has nothing to delete")
    }

    @Test func aSaveAnsweredAfterCloseSaysNothing() async throws {
        let mail = try demo()
        let model = try await opened(mail)
        defer { mail.close() }
        let form = try await newForm(model)
        form.values.name = "Late"
        form.set("not an address", .emails, row: 0)
        let saving = Task { await model.saveForm() }
        model.close()
        await saving.value
        #expect(model.form == nil)
        #expect(form.error == nil, "the refusal came to a window that was gone")
        model.heard(page: .form(form: form.data))
        #expect(model.form == nil, "a closed space draws no form")
    }

    @Test func theFormRenders() async throws {
        let mail = try demo()
        let main = MainModel(mail: mail)
        defer { main.stop(); mail.close() }
        await main.start()
        try await until("the look") { main.listLook != nil }
        let model = main.contacts
        await model.open()
        try await until("the people") { model.list?.rows.count == 12 }
        let pictures = ThreadRowRenderTests()
        let palette = main.listLook?.palette ?? []
        let saved = try await editForm(model)
        for dark in [false, true] {
            let drawn = try pictures.render(
                ContactForm(form: saved, model: model, palette: palette)
                    .background(Color(nsColor: .windowBackgroundColor)),
                named: "contacts-form-\(dark ? "dark" : "light")", dark: dark,
                size: CGSize(width: 640, height: 900))
            #expect(drawn > 1000, "the form draws: \(drawn) inked pixels")
        }
        let url = try picture(600, 400)
        defer { try? FileManager.default.removeItem(at: url) }
        await saved.pick(url)
        let crop = try pictures.render(
            PhotoCropSheet(form: saved).background(Color(nsColor: .windowBackgroundColor)),
            named: "contacts-crop", dark: false, size: CGSize(width: 340, height: 520))
        #expect(crop > 600, "the crop sheet draws: \(crop) inked pixels")
    }
}
