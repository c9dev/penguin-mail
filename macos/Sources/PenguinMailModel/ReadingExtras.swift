import AppKit
import Foundation
import Observation
import PenguinMailFFI

/// Prints the page. The web view hands its action over once it exists.
@MainActor
public final class PagePrinter {
    public var action: (@MainActor () -> Void)?
    public init() {}
    public func print() { action?() }
}

/// What reading a message offers beyond its page: remembering a sender's
/// pictures, the source, saving as a file, and the text size. Rust names
/// the choices, the files and the words; this asks for the panels.
extension Conversation {
    /// Remembers `sender`, the address the offer named, or their whole
    /// domain, and says what happened.
    public func alwaysLoadImages(sender: String, domain: Bool) async {
        guard let asked = session else { return }
        remember = nil
        let id = asked.id
        guard let line = try? await asked.handle.alwaysLoadImages(sender: sender, domain: domain)
        else { return }
        // The words are for the conversation that asked; the change is made.
        guard session?.id == id else { return }
        say(line)
    }

    /// Takes the offer back without remembering anyone.
    public func dismissRemember() { remember = nil }

    /// The choices Always Load Images puts to the person, or nil when the
    /// newest message names no sender.
    public func rememberChoices() async -> RememberData? {
        guard let handle = session?.handle else { return nil }
        return (try? await handle.rememberChoices()) ?? nil
    }

    /// Shows the message `message` names as it arrived, or the one the
    /// conversation is about, in a window of its own.
    public func viewSource(message: String? = nil) async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        let found: SourceData
        do {
            if let sourcer {
                found = try await sourcer(handle, message)
            } else {
                found = try await handle.source(messageId: message)
            }
        } catch {
            // The conversation left, or the message is gone.
            if let reason = (error as? FfiError)?.reason, session?.id == id { say(reason) }
            return
        }
        // The text is for the conversation that asked.
        guard session?.id == id else { return }
        showSource(found)
    }

    /// Saves one message as an `.eml` file, or the newest when none is
    /// named.
    public func exportMessage(_ message: String? = nil) async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        guard let name = (try? await handle.exportMessageName(messageId: message)) ?? nil,
            let url = await chooseFile(name), session?.id == id
        else { return }
        say(L.exporting)
        guard let line = try? await handle.exportMessage(messageId: message, to: url.path) else { return }
        Self.quarantine(url)
        guard session?.id == id else { return }
        say(line)
    }

    /// Saves the whole conversation as an mbox file.
    public func exportConversation() async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        guard let name = (try? await handle.exportName()) ?? nil,
            let url = await chooseFile(name), session?.id == id
        else { return }
        guard let line = try? await handle.exportConversation(to: url.path) else { return }
        Self.quarantine(url)
        guard session?.id == id else { return }
        say(line)
    }

    /// Makes the text a step bigger (1) or smaller (-1), or normal (0), and
    /// keeps it in the settings.
    public func stepTextSize(_ step: Int32) async {
        if let now = try? await mail.stepTextSize(step: step) { zoom = now }
    }

    /// Reads the text size the settings keep.
    public func readTextSize() async {
        if let now = try? await mail.textZoom() { zoom = now }
    }
}

/// Words Swift says that Rust has no string for: only the ones GTK also
/// says through its own table.
enum L {
    static var exporting: String { tr("Exporting…") }
}

/// A message's source, in a window of its own.
@MainActor @Observable
public final class SourceModel {
    public let data: SourceData
    /// Asks where to put the file, given its name.
    public var chooseFile: (String) async -> URL? = { _ in nil }
    public private(set) var failure: String?

    public init(_ data: SourceData) { self.data = data }

    /// Writes the message as it arrived, under the name Rust chose.
    public func save() async {
        guard let url = await chooseFile(data.fileName) else { return }
        do {
            try data.raw.write(to: url)
            Conversation.quarantine(url)
        } catch {
            failure = error.localizedDescription
        }
    }
}
