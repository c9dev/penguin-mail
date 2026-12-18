import AppKit
import PenguinMailModel
import UniformTypeIdentifiers

/// The system file panels, as a sheet on the front window when there is one.
@MainActor
enum FilePanels {
    /// Where the person saves `name`, opening where downloads go. Nil when
    /// they cancel.
    static func save(named name: String) async -> URL? {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = name
        panel.directoryURL = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
        panel.title = tr("Save As…")
        let answer = await run(panel)
        return answer == .OK ? panel.url : nil
    }

    /// The folder Save All writes into, opening where downloads go. Nil
    /// when they cancel.
    static func chooseFolder() async -> URL? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.directoryURL = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
        panel.title = tr("Save Attachments")
        let answer = await run(panel)
        return answer == .OK ? panel.url : nil
    }

    /// The files the person picks to attach.
    static func attach() async -> [URL] {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.title = tr("Attach Files…")
        let answer = await run(panel)
        return answer == .OK ? panel.urls : []
    }

    /// The pictures the person picks to put in a message.
    static func pictures() async -> [URL] {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [.image]
        panel.title = tr("Insert Image")
        let answer = await run(panel)
        return answer == .OK ? panel.urls : []
    }

    /// The key file Google gave for the person's own project, from where
    /// downloads go. Nil when they cancel.
    static func keyFile() async -> URL? {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.json]
        panel.canChooseDirectories = false
        panel.directoryURL = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
        panel.title = tr("Key File")
        let answer = await run(panel)
        return answer == .OK ? panel.url : nil
    }

    private static func run(_ panel: NSSavePanel) async -> NSApplication.ModalResponse {
        if let window = NSApp.keyWindow {
            return await panel.beginSheetModal(for: window)
        }
        return await withCheckedContinuation { continuation in
            panel.begin { continuation.resume(returning: $0) }
        }
    }
}
