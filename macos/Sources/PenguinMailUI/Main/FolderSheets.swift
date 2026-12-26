import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The sheet that asks for a label or folder's name, to make one or rename
/// one. Rust words the heading and the field; a failure stays under it.
struct FolderFormSheet: View {
    let organize: Organize
    @Bindable var form: FolderForm
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(form.data.heading).font(.headline)
            if let body = form.data.body {
                Text(body).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            TextField(form.data.placeholder, text: $form.text)
                .focused($focused)
                .onSubmit { Task { await organize.submit() } }
                .accessibilityLabel(form.data.heading)
            if let failure = form.failure {
                Text(failure).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Spacer()
                Button(tr("Cancel"), role: .cancel) { organize.cancelForm() }
                    .keyboardShortcut(.cancelAction)
                Button(form.data.verb) { Task { await organize.submit() } }
                    .keyboardShortcut(.defaultAction).seasonFilled()
                    .disabled(form.working || form.text.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .padding(20)
        .frame(width: 380)
        .onAppear { focused = true }
    }
}

/// The alerts the folder menus raise: the question before a label goes.
struct FolderAlerts: ViewModifier {
    let model: MainModel

    func body(content: Content) -> some View {
        content
            .sheet(item: Binding(get: { model.organize.form }, set: { if $0 == nil { model.organize.cancelForm() } })) { form in
                FolderFormSheet(organize: model.organize, form: form)
            }
            .alert(
                model.organize.deleting?.question.heading ?? "",
                isPresented: Binding(get: { model.organize.deleting != nil }, set: { _ in }),
                presenting: model.organize.deleting
            ) { asked in
                Button(tr("Cancel"), role: .cancel) { Task { await model.organize.answerDelete(false) } }
                Button(asked.question.verb, role: .destructive) { Task { await model.organize.answerDelete(true) } }
            } message: { asked in
                Text(asked.question.body)
            }
            .sheet(item: Binding(get: { model.customizing }, set: { if $0 == nil { model.endCustomize() } })) { sheet in
                CustomizeMailboxesSheet(model: model, customize: sheet)
            }
            .sheet(item: Binding(get: { model.smartEditor }, set: { if $0 == nil { model.endSmartEditor() } })) { editor in
                SmartMailboxSheet(model: model, editor: editor)
            }
            .sheet(item: Binding(get: { model.folders }, set: { if $0 == nil { model.endManageFolders() } })) { folders in
                ManageFoldersSheet(model: model, folders: folders)
            }
    }
}

/// A label dragged from one sidebar row to another, to nest it.
struct DraggedLabel: Codable {
    let account: Int64
    let id: String
}

/// What a sidebar row takes, which says itself what it is. A row has one drop
/// area for both: two would lie over each other, and a drag may reach only
/// the one on top.
enum SidebarDrop: Codable, Transferable {
    case threads(DraggedThreads)
    case label(DraggedLabel)

    static var transferRepresentation: some TransferRepresentation {
        CodableRepresentation(contentType: .json)
    }

    var threads: [ThreadKey] {
        if case .threads(let dragged) = self { dragged.threads } else { [] }
    }

    var label: DraggedLabel? {
        if case .label(let dragged) = self { dragged } else { nil }
    }
}
