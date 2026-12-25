import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Name This Account: the sidebar shows the name instead of the address.
struct AccountNamingSheet: View {
    let sheets: AccountSheets
    @Bindable var sheet: AccountNaming

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(sheet.look.renameTitle).font(.headline)
            Text(sheet.look.renameBody).foregroundStyle(.secondary)
            TextField(sheet.look.placeholder, text: $sheet.name)
                .onSubmit { Task { await sheets.saveRename() } }
            HStack {
                Button(tr("Cancel")) { sheets.naming = nil }.keyboardShortcut(.cancelAction)
                Spacer()
                Button(tr("Save")) { Task { await sheets.saveRename() } }
                    .buttonStyle(.borderedProminent).seasonFilled()
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 400)
    }
}

/// Remove Account: what it loses, in Rust's words, then the answer.
struct AccountRemovalSheet: View {
    let sheets: AccountSheets
    let sheet: AccountRemoval

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(sheet.question.title).font(.headline)
            Text(sheet.question.body).fixedSize(horizontal: false, vertical: true)
            if let failure = sheet.failure { Text(failure).foregroundStyle(.red) }
            HStack {
                Button(tr("Cancel")) { sheets.cancelRemoval() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(sheet.working)
                Spacer()
                if sheet.working { ProgressView().controlSize(.small) }
                Button(sheet.question.confirm, role: .destructive) {
                    Task { await sheets.confirmRemove() }
                }
                .disabled(sheet.working)
            }
        }
        .padding(20)
        .frame(width: 420)
    }
}
