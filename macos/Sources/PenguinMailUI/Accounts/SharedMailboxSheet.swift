import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Add Shared Mailbox: the address of a mailbox the administrator gave the
/// account Full Access to, and the Microsoft sign-in that checks it.
public struct SharedMailboxSheet: View {
    @Bindable var sheet: SharedMailbox
    let dismiss: () -> Void

    public init(sheet: SharedMailbox, dismiss: @escaping () -> Void) {
        self.sheet = sheet
        self.dismiss = dismiss
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(tr("Add Shared Mailbox")).font(.headline)
            Text(sheet.description).foregroundStyle(.secondary)
            TextField(tr("Shared Mailbox Address"), text: $sheet.address)
                .textContentType(.emailAddress)
                .disabled(sheet.phase != .typing)
                .onSubmit { if sheet.canAdd { Task { await sheet.add() } } }
            if let status = sheet.status {
                HStack(alignment: .firstTextBaseline) {
                    if sheet.phase == .waiting { ProgressView().controlSize(.small) }
                    Text(status).foregroundStyle(sheet.phase == .waiting ? .secondary : .primary)
                }
                .accessibilityElement(children: .combine)
            }
            HStack {
                Button(tr("Cancel")) {
                    if sheet.phase == .waiting { sheet.cancelWait() } else { dismiss() }
                }
                .keyboardShortcut(.cancelAction)
                if sheet.phase == .waiting {
                    Button(tr("Open Page Again")) { sheet.openPageAgain() }
                        .disabled(sheet.pageURL == nil)
                }
                Spacer()
                Button(tr("Add Shared Mailbox")) { Task { await sheet.add() } }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!sheet.canAdd)
            }
        }
        .padding(20)
        .frame(width: 460)
    }
}
