import Foundation
import Observation
import PenguinMailFFI

/// What an account's own menu does besides the rest of the sidebar's: name
/// it, color it, take it away. Rust words every question and decides what
/// a removal asks; this holds the sheets. A sheet closed while the core is
/// answering takes the answer for nothing.
@MainActor @Observable
public final class AccountNaming: Identifiable {
    public let account: Int64
    public let look: AccountLook
    public var name: String

    init(account: Int64, look: AccountLook) {
        self.account = account
        self.look = look
        name = look.name
    }
}

@MainActor @Observable
public final class AccountRemoval: Identifiable {
    public let account: Int64
    public private(set) var question: RemoveQuestion
    /// Said under the question when the removal failed.
    public private(set) var failure: String?
    public private(set) var working = false
    /// Messages could not be called back: the next Remove goes anyway.
    fileprivate var anyway = false

    init(account: Int64, question: RemoveQuestion) {
        self.account = account
        self.question = question
    }

    fileprivate func ask(_ next: RemoveQuestion) {
        question = next
        anyway = true
    }

    fileprivate func fail(_ line: String) {
        failure = line
    }

    fileprivate func work(_ on: Bool) {
        working = on
    }
}

extension MainModel {
    /// Name This Account…: the sheet with the name the sidebar shows now.
    public func beginRename(account: Int64) async {
        guard let look = try? await mail.accountLook(account: account) else { return }
        naming = AccountNaming(account: account, look: look)
    }

    /// Save, in the naming sheet. A blank name goes back to the address.
    public func saveRename() async {
        guard let sheet = naming else { return }
        naming = nil
        try? await mail.renameAccount(account: sheet.account, name: sheet.name)
    }

    /// The account's color, from the palette Rust lists.
    public func setColor(account: Int64, index: UInt32) async {
        try? await mail.setAccountColor(account: account, index: index)
    }

    /// The palette's colors, for the Color menu.
    public func colorChoices() async -> [ColorChoice] {
        guard let id = accounts.first?.id,
            let look = try? await mail.accountLook(account: id)
        else { return [] }
        return look.colors
    }

    /// Remove Account…: Rust's question, with what is lost.
    public func beginRemove(account: Int64) async {
        guard removing == nil,
            let question = try? await mail.removeQuestion(account: account)
        else { return }
        // A question that could not be asked says why, and the account stays.
        guard !question.confirm.isEmpty else { return say(question.body) }
        removing = AccountRemoval(account: account, question: question)
    }

    /// Remove, in the question. Messages the server holds are called back
    /// first; when some stay, the question asks again.
    public func confirmRemove() async {
        guard let sheet = removing, !sheet.working else { return }
        sheet.work(true)
        let answer = try? await mail.removeAccount(account: sheet.account, anyway: sheet.anyway)
        sheet.work(false)
        guard removing === sheet, let answer else { return }
        switch answer {
        case .removed(let line):
            removing = nil
            say(line)
        case .stillHeld(let question):
            sheet.ask(question)
        case .failed(let line):
            sheet.fail(line)
        case .nothing:
            removing = nil
        }
    }
}
