import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Manage Folders: a search field, then the account's folders as a tree,
/// each with a box for whether the sidebar shows it. Inbox and the folders
/// mail is filed into are always shown, and a parent that holds no mail has
/// no box. Rust words every line and every failure.
struct ManageFoldersSheet: View {
    let model: MainModel
    @Bindable var folders: ManageFolders
    @State private var text = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(fill(tr("Folders of {account}"), ["account": folders.email])).font(.headline)
            if let page = folders.page {
                Text(page.explanation).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                TextField(page.searchPlaceholder, text: $text)
                    .textFieldStyle(.roundedBorder)
                    .accessibilityLabel(page.searchPlaceholder)
                    .onChange(of: text) { _, typed in Task { await folders.search(typed) } }
                if let problem = page.problem {
                    ContentUnavailableView(tr("Could Not List the Folders"), systemImage: "exclamationmark.triangle", description: Text(problem))
                } else if page.rows.isEmpty {
                    ContentUnavailableView(page.empty, systemImage: "magnifyingglass")
                } else {
                    List(page.rows, id: \.id) { row in
                        FolderLine(folders: folders, row: row)
                    }
                    .listStyle(.plain)
                }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            if let failure = folders.failure {
                Text(failure).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Spacer()
                Button(tr("Done")) { model.endManageFolders() }.keyboardShortcut(.defaultAction).seasonFilled()
            }
        }
        .padding(20)
        .frame(width: 440, height: 580)
    }
}

private struct FolderLine: View {
    let folders: ManageFolders
    let row: FolderLineData

    var body: some View {
        HStack(spacing: 6) {
            Color.clear.frame(width: CGFloat(row.depth) * 16, height: 1)
            Button {
                Task { await folders.flip(row.path) }
            } label: {
                Image(systemName: row.expanded ? "chevron.down" : "chevron.right")
            }
            .buttonStyle(.plain)
            .opacity(row.children ? 1 : 0)
            .disabled(!row.children)
            .accessibilityLabel(row.arrow)
            Toggle(isOn: Binding(get: { row.on }, set: { on in Task { await folders.set(row, on: on) } })) {
                Text(row.name)
            }
            .disabled(row.check != .toggle)
            .opacity(row.check == .none ? 0.5 : 1)
            .accessibilityLabel(row.spoken)
        }
    }
}
