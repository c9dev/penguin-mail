import Foundation
import PenguinMailFFI

/// What an attachment does: Quick Look on a scratch copy Rust writes, and
/// Save All into a folder. Rust names the file, the copy and the words;
/// this asks for the panels and hands the answers on.
extension Conversation {
    /// Shows the attachment `item` in Quick Look, or says why it cannot.
    public func preview(_ item: AttachmentRow) async {
        guard let asked = session else { return }
        let (id, handle) = (asked.id, asked.handle)
        let shown: PreviewData
        do {
            if let previewer {
                shown = try await previewer(handle, item.id)
            } else {
                shown = try await handle.previewAttachment(id: item.id)
            }
        } catch {
            // The conversation left, or the file is no longer listed.
            return
        }
        switch shown {
        case .file(let path):
            // The answer is for the conversation that asked: the copy of
            // one the person left goes back at once.
            guard session?.id == id else {
                handle.forgetPreview(path: path)
                return
            }
            // A copy another program may open is marked as one that came
            // by mail, as a saved file is. A file Quick Look must not show
            // can still be saved.
            let copy = URL(fileURLWithPath: path)
            guard Self.mayQuickLook(copy) else {
                handle.forgetPreview(path: path)
                await save(item)
                return
            }
            quickLook(copy) { handle.forgetPreview(path: path) }
        case .message(let file):
            // A window for the message, or nothing when the person left
            // this conversation meanwhile: the held message goes with it.
            guard session?.id == id else {
                handle.forgetLoose(id: file.id)
                return
            }
            openMessage(file)
        case .failed(let line):
            guard session?.id == id else { return }
            say(line)
        }
    }

    /// Asks where to put every file of a message, writes them there, and
    /// says how many went. Each file is marked as one that came by mail.
    public func saveAll(message messageId: String) async {
        guard let asked = session, let folder = await chooseFolder() else { return }
        let (id, handle) = (asked.id, asked.handle)
        guard session?.id == id else { return }
        guard let saved = try? await handle.saveAll(messageId: messageId, folder: folder.path) else {
            return
        }
        // The files are written whatever became of the window, and each is
        // marked as one that came by mail; only the words go with it.
        for path in saved.paths { Self.quarantine(URL(fileURLWithPath: path)) }
        guard session?.id == id, !saved.line.isEmpty else { return }
        say(saved.line)
    }
}
