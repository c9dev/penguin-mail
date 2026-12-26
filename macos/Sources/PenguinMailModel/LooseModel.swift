import Foundation
import Observation
import PenguinMailFFI

/// A message read from its own bytes, in a window of its own: an `.eml`
/// file, or a message attached to another. It is in no mailbox, so only
/// reading, Reply and Forward, Find, Print, View Source and Export act on
/// it; Rust names the title and holds the bytes.
@MainActor @Observable
public final class LooseModel {
    public let conversation: Conversation
    /// What Rust holds for the window until it shows the message.
    public let file: LooseFileData
    /// What to say at the bottom of the window, once.
    public private(set) var toast: String? { didSet { toastTurn += 1 } }
    /// Counts the lines said, so the same words said again start their time
    /// over and are read out again.
    public private(set) var toastTurn = 0

    /// Where a draft goes once Rust has made one. The host sets it.
    public var compose: (DraftData) -> Void = { _ in }
    private let mail: PenguinMail
    private var started = false

    public init(mail: PenguinMail, file: LooseFileData) {
        self.mail = mail
        self.file = file
        conversation = Conversation(mail: mail)
        conversation.say = { [weak self] text in self?.toast = text }
        conversation.writeTo = { [weak self] address in
            guard let self else { return }
            Task { await self.mailto(mailtoURI(for: address)) }
        }
    }

    /// The window's title: the subject, or "Message" until it is read.
    public var title: String { conversation.looseTitle?.title ?? tr("Message") }
    /// The line under the title: the file's name, or the message this one
    /// was attached to.
    public var subtitle: String { conversation.looseTitle?.subtitle ?? "" }
    /// Whether Reply and Forward can go out: false when the app has no
    /// account to send from.
    public var answerable: Bool { file.answerable }

    public var theme: ThemeKind {
        get { conversation.theme }
        set { conversation.theme = newValue }
    }

    /// Asks the person where to put a file; see `Conversation.chooseFile`.
    public var chooseFile: (String) async -> URL? {
        get { conversation.chooseFile }
        set { conversation.chooseFile = newValue }
    }

    /// Shows the message. The host calls it as the window opens.
    public func start() {
        guard !started else { return }
        started = true
        conversation.showLoose(file)
    }

    /// Lets go of the core's handle, and of the message when the window
    /// closed before it showed.
    public func stop() {
        if !started { mail.forgetLooseFile(id: file.id) }
        conversation.leave()
    }

    @ObservationIgnored private(set) lazy var replying = Replying(mail: mail)

    public func respond(_ kind: ReplyKindData) async {
        guard answerable, let key = conversation.key, conversation.looseTitle != nil else { return }
        do {
            guard let draft = try await replying.respond(kind, to: key, say: { [weak self] in self?.toast = $0 })
            else { return }
            compose(draft)
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    /// A `mailto:` link in the message: a new message filled in from it.
    public func mailto(_ uri: String) async {
        do {
            compose(try await mail.mailto(account: conversation.key?.account, uri: uri))
        } catch {
            toast = (error as? FfiError).flatMap(\.reason) ?? error.localizedDescription
        }
    }

    public func dismissToast() {
        toast = nil
    }
}

extension LooseModel: MenuTarget {
    public func menuRun(_ id: CommandId) async {
        switch id {
        case .reply: await respond(.reply)
        case .replyAll: await respond(.replyAll)
        case .forward: await respond(.forward)
        case .print: conversation.printer.print()
        case .export: await conversation.exportMessage()
        case .viewSource: await conversation.viewSource()
        default: break
        }
    }

    public func menuIsOn(_ id: CommandId) -> Bool {
        switch id {
        case .reply, .replyAll, .forward: answerable
        case .print, .export, .viewSource: true
        default: false
        }
    }

    public func menuTitle(_ id: CommandId, or fallback: String) -> String { fallback }

    public func menuFind(_ step: FindStep) async {
        await conversation.menuFind(step)
    }

    public func menuStepTextSize(_ step: Int32) async {
        await conversation.stepTextSize(step)
    }
}
