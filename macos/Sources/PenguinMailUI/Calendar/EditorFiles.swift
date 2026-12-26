import AppKit
import PenguinMailFFI
import PenguinMailModel
import SwiftUI
import UniformTypeIdentifiers

/// Notes: a text editor.
struct EditorNotesSection: View {
    @Bindable var editor: EventEditorModel

    var body: some View {
        Section(tr("Notes")) {
            TextEditor(text: $editor.notes)
                .frame(minHeight: 72)
                .scrollContentBackground(.hidden)
                .disabled(editor.form.locked.contains(.notes))
                .accessibilityLabel(tr("Notes"))
        }
    }
}

/// The files on the event: the system's icon for each type, its title, Rust's
/// note, a progress bar and Cancel Upload while it goes up, Share with
/// guests, Remove, and Attach File….
struct EditorFilesSection: View {
    let editor: EventEditorModel
    @Environment(CalendarModel.self) private var calendar: CalendarModel?

    private var form: EventFormData { editor.form }

    var body: some View {
        if form.attach != nil || !form.files.isEmpty {
            Section(tr("Attachments")) {
                if let note = form.filesNote {
                    Text(note).font(.caption).foregroundStyle(.red)
                }
                ForEach(Array(form.files.enumerated()), id: \.offset) { index, file in
                    row(index, file)
                }
                if let attach = form.attach {
                    Button {
                        Task { await editor.attach() }
                    } label: {
                        Label(attach, systemImage: "paperclip")
                    }
                }
            }
        }
    }

    private func row(_ index: Int, _ file: FormFileData) -> some View {
        HStack(spacing: 8) {
            Image(nsImage: Self.icon(file.mime)).resizable().frame(width: 20, height: 20)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(file.title).lineLimit(1)
                if let note = file.note {
                    Text(note).font(.caption).foregroundStyle(.secondary)
                }
                if file.state == .uploading {
                    if file.sent >= 0 {
                        ProgressView(value: file.sent).frame(width: 140)
                    } else {
                        ProgressView().progressViewStyle(.linear).frame(width: 140)
                    }
                }
            }
            Spacer()
            if let grant = file.grantTitle {
                Button(tr("Grant Access")) { editor.grantAccess() }.accessibilityLabel(grant)
            }
            if let share = file.share, let title = file.shareTitle {
                Toggle("", isOn: Binding(get: { share }, set: { editor.setShare(index, $0) }))
                    .labelsHidden()
                    .help(tr("Share with guests"))
                    .accessibilityLabel(title)
            }
            if let id = file.upload, let cancel = file.cancelTitle {
                Button {
                    editor.cancelUpload(id)
                } label: {
                    Image(systemName: "stop.circle").foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .help(tr("Cancel Upload"))
                .accessibilityLabel(cancel)
            }
            if let remove = file.removeTitle {
                Button {
                    editor.detach(index)
                } label: {
                    Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .help(tr("Remove"))
                .accessibilityLabel(remove)
            }
        }
        .contentShape(Rectangle())
        .onTapGesture { if let url = file.url { calendar?.openURL(url) } }
        .accessibilityElement(children: .contain)
    }

    /// The system's icon for a file of type `mime`.
    static func icon(_ mime: String) -> NSImage {
        let type = UTType(mimeType: mime) ?? .data
        return NSWorkspace.shared.icon(for: type)
    }
}

/// More: the event's color, whether it shows as busy, and Private.
struct EditorMoreSection: View {
    let editor: EventEditorModel

    private var form: EventFormData { editor.form }

    var body: some View {
        Section(tr("More")) {
            Picker(
                tr("Color"),
                selection: Binding(get: { Int(form.color ?? 0) }, set: { editor.setColor($0) })
            ) {
                ForEach(Array(form.colors.enumerated()), id: \.offset) { index, color in
                    HStack(spacing: 6) {
                        Circle()
                            .fill(color.hex.isEmpty ? Color.secondary : Color(hex: color.hex))
                            .frame(width: 9, height: 9)
                        Text(color.name)
                    }
                    .tag(index)
                }
            }
            .disabled(form.locked.contains(.color))
            if !form.typed {
                Toggle(
                    tr("Show as busy"),
                    isOn: Binding(get: { form.busy }, set: { editor.setBusy($0) })
                )
                .disabled(form.locked.contains(.busy))
            }
            Toggle(
                tr("Private"),
                isOn: Binding(get: { form.private }, set: { editor.setPrivate($0) })
            )
            .disabled(form.locked.contains(.private))
            Text(tr("Only people who can change this calendar see the details"))
                .font(.caption).foregroundStyle(.secondary)
        }
    }
}
