import Foundation
import PenguinMailFFI

extension MainModel {
    /// Saves the selected conversations as one mbox file, or the one on
    /// screen when nothing else is selected, under the name Rust gives.
    public func exportSelection() async {
        let chosen = rows.map(\.key).filter { selected.contains($0) }
        guard chosen.count > 1 else { return await conversation.exportConversation() }
        guard let name = try? await mail.exportName(keys: chosen), !name.isEmpty,
            let url = await chooseFile(name)
        else { return }
        say(L.exporting)
        guard let line = try? await mail.export(keys: chosen, to: url.path) else { return }
        // What is in it came by mail, as a saved attachment did.
        Conversation.quarantine(url)
        say(line)
    }
}
