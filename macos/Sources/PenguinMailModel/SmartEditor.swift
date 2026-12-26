import Foundation
import Observation
import PenguinMailFFI

/// The smart mailbox editor's sheet. Rust holds the fields, the choices and
/// what it refuses; this holds what the person has typed. A sheet closed
/// while Rust answers takes the answer for nothing, though a save already
/// made stays.
@MainActor @Observable
public final class SmartEditor: Identifiable {
    public let id = UUID()
    public private(set) var data: SmartEditorData?
    public var form: SmartFormData?
    /// What Rust said against the form.
    public private(set) var failure: String?
    public private(set) var working = false

    @ObservationIgnored private let handle: SmartEditorHandle
    @ObservationIgnored private var closed = false

    /// Said when the mailbox is saved, with its id.
    @ObservationIgnored public var saved: (String) -> Void = { _ in }

    /// How the form goes to Rust; tests put their own here to hold an answer.
    @ObservationIgnored var send: (@MainActor (SmartFormData) async -> SmartSaved?)?

    public init(handle: SmartEditorHandle) {
        self.handle = handle
    }

    /// Opens the editor for the smart mailbox `id`, or a new one.
    public static func open(mail: PenguinMail, id: String?) async -> SmartEditor? {
        guard let handle = try? await mail.openSmartEditor(id: id) else { return nil }
        return SmartEditor(handle: handle)
    }

    public func load() async {
        guard let loaded = try? await handle.load() else { return }
        guard !closed else { return }
        data = loaded
        form = loaded.form
    }

    /// Adds a condition row, as Rust starts one.
    public func addCondition() {
        guard let data, form != nil else { return }
        form?.conditions.append(data.choices.newCondition)
    }

    public func removeCondition(at index: Int) {
        guard form?.conditions.indices.contains(index) == true else { return }
        form?.conditions.remove(at: index)
    }

    /// Changes what the condition at `index` looks at. One that was taken
    /// out takes nothing: SwiftUI may write to its row once more.
    public func set(field: UInt32, in index: Int) {
        guard form?.conditions.indices.contains(index) == true else { return }
        form?.conditions[index].field = field
    }

    /// Changes the words of the condition at `index`, if it is still there.
    public func set(text: String, in index: Int) {
        guard form?.conditions.indices.contains(index) == true else { return }
        form?.conditions[index].text = text
    }

    /// Ticks or unticks a mailbox in the condition at `index`.
    public func toggle(pick: String, in index: Int) {
        guard form?.conditions.indices.contains(index) == true, var condition = form?.conditions[index] else { return }
        if let at = condition.picked.firstIndex(of: pick) {
            condition.picked.remove(at: at)
        } else {
            condition.picked.append(pick)
        }
        form?.conditions[index] = condition
    }

    /// Sends the form. Rust's refusal stays on the sheet.
    public func save() async {
        guard let form, !working else { return }
        working = true
        failure = nil
        let answer: SmartSaved?
        if let send {
            answer = await send(form)
        } else {
            answer = try? await handle.save(form: form)
        }
        guard !closed else { return }
        working = false
        switch answer {
        case .saved(let id): saved(id)
        case .problem(let line): failure = line
        case .nothing, nil: break
        }
    }

    public func stop() {
        closed = true
        handle.close()
    }
}

/// What the sender's popover shows for one address.
@MainActor @Observable
public final class SenderCard: Identifiable {
    public let id = UUID()
    public private(set) var data: SenderCardData
    @ObservationIgnored private let mail: PenguinMail
    @ObservationIgnored private var closed = false
    @ObservationIgnored public var say: (String) -> Void = { _ in }
    /// Starts a message to an address. The host sets it; a window that
    /// cannot write leaves it nil and the buttons go.
    @ObservationIgnored public var write: ((String) -> Void)?
    /// Searches mail for the words Rust built. A host that can sets it.
    @ObservationIgnored public var searchMail: ((String) -> Void)?
    /// Opens the person in Contacts. A host that has Contacts sets it.
    @ObservationIgnored public var showContact: ((String) -> Void)?

    /// Whether Show in Contacts is offered: the host has Contacts, and the
    /// address book holds the person.
    public var canShowInContacts: Bool { showContact != nil && data.contact.found != nil }

    /// An address row, or New Message: starts a message to `address`.
    public func writeTo(_ address: String) { write?(address) }

    /// All Their Mail.
    public func allMail() { searchMail?(data.contact.allMail) }

    /// Show in Contacts.
    public func showInContacts() {
        guard canShowInContacts else { return }
        showContact?(data.contact.email)
    }

    init(mail: PenguinMail, data: SenderCardData) {
        self.mail = mail
        self.data = data
    }

    public static func open(mail: PenguinMail, address: String, name: String? = nil) async -> SenderCard? {
        guard let data = try? await mail.senderCard(email: address, name: name) else { return nil }
        return SenderCard(mail: mail, data: data)
    }

    public func toggleVip() async {
        let who = data.name.isEmpty ? data.address : data.name
        guard let line = try? await mail.toggleVip(email: data.address, name: data.name, who: who) else { return }
        guard !closed else { return }
        say(line)
        if let fresh = try? await mail.senderCard(email: data.address, name: data.contact.name), !closed { data = fresh }
    }

    public func stop() {
        closed = true
    }
}
