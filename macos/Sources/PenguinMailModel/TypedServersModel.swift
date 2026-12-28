import Foundation
import Observation
import PenguinMailFFI

/// The Calendar and Contacts Servers sheet of one account. Rust words it
/// and checks each address with its login; this holds what the person typed
/// and shows Rust's line when a server was not taken. A password lives here
/// only while the sheet is open.
@MainActor @Observable
public final class TypedServersModel: Identifiable {
    public let id = UUID()
    public let account: Int64
    public let sheet: TypedServersData

    /// What the fields hold. A calendar account has no calendar group, and
    /// its calendar fields stay empty.
    public var calendarURL: String
    public var calendarUser: String
    public var calendarPassword = ""
    public var contactsURL: String
    public var contactsUser: String
    public var contactsPassword = ""

    /// Rust's line when a server was not taken.
    public private(set) var problem: String?
    public private(set) var saving = false
    /// The question over the sheet while a server's certificate waits.
    public private(set) var certificate: CertificateQuestion?
    /// Whether the sheet was closed, by Save or by the person.
    public private(set) var closed = false

    /// Tells the window the servers were kept, so its pane reads them again.
    @ObservationIgnored var kept: () async -> Void = {}
    /// Asks the sheet to go away once the servers were kept.
    @ObservationIgnored public var dismiss: () -> Void = {}

    @ObservationIgnored private let mail: PenguinMail
    /// How the typed servers are sent; tests hold the answer here.
    @ObservationIgnored var sender: (@MainActor (Int64, TypedServerInput, TypedServerInput) async throws -> TypedServersOutcome)?

    init(mail: PenguinMail, account: Int64, sheet: TypedServersData) {
        self.mail = mail
        self.account = account
        self.sheet = sheet
        calendarURL = sheet.calendar?.url ?? ""
        calendarUser = sheet.calendar?.user ?? ""
        contactsURL = sheet.contacts.url
        contactsUser = sheet.contacts.user
    }

    /// Asks Rust for the sheet of `account`, or nothing when it is gone.
    public static func open(mail: PenguinMail, account: Int64) async -> TypedServersModel? {
        guard let sheet = try? await mail.typedServers(account: account) else { return nil }
        return TypedServersModel(mail: mail, account: account, sheet: sheet)
    }

    /// Sends what is typed. Rust leaves a server alone whose address and
    /// user name are as they were and whose password was not typed again,
    /// so what is sent is just the fields as they stand.
    public func save() async {
        guard !saving, !closed else { return }
        saving = true
        problem = nil
        let calendar = TypedServerInput(url: calendarURL, user: calendarUser, password: calendarPassword)
        let contacts = TypedServerInput(url: contactsURL, user: contactsUser, password: contactsPassword)
        let outcome: TypedServersOutcome?
        if let sender {
            outcome = try? await sender(account, calendar, contacts)
        } else {
            outcome = try? await mail.useTypedServers(account: account, calendar: calendar, contacts: contacts)
        }
        // A sheet closed while the answer was on its way has nothing to
        // show it on and no password to keep.
        guard !closed else { return }
        saving = false
        switch outcome {
        case .done:
            await kept()
            close()
            dismiss()
        case .certificate(let review):
            certificate = CertificateQuestion(review: review) { [weak self] accept in
                self?.certificate = nil
                guard accept else { return }
                Task { [weak self] in await self?.accept(review) }
            }
        case .said(let words):
            problem = words
        case nil:
            break
        }
    }

    /// Keeps the certificate the person accepted, then saves again.
    private func accept(_ review: CertificateReview) async {
        do { try await mail.acceptCertificate(account: account, pin: review.pin) } catch {
            problem = tr("Could not keep the certificate")
            return
        }
        await save()
    }

    /// Closes the sheet: the passwords go, and an answer still on its way
    /// is dropped.
    public func close() {
        closed = true
        certificate = nil
        calendarPassword = ""
        contactsPassword = ""
    }
}
