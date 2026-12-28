import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Typing an account's calendar and contacts servers, for ones discovery did
/// not find. Rust words the sheet and checks each address; a password is a
/// secure field and is gone once the sheet closes.
struct TypedServersSheet: View {
    @Bindable var model: TypedServersModel

    var body: some View {
        VStack(spacing: 0) {
            Form {
                Section {
                    if let calendar = model.sheet.calendar {
                        GroupFields(
                            group: calendar, url: $model.calendarURL, user: $model.calendarUser,
                            password: $model.calendarPassword)
                    }
                } header: {
                    Text(model.sheet.title).font(.headline)
                } footer: {
                    Text(model.sheet.description)
                }
                Section {
                    GroupFields(
                        group: model.sheet.contacts, url: $model.contactsURL, user: $model.contactsUser,
                        password: $model.contactsPassword)
                }
                if model.sheet.calendar == nil {
                    // A calendar account has only the book to type, so the
                    // description sits under it.
                    Section { Text(model.sheet.description).foregroundStyle(.secondary) }
                }
            }
            .formStyle(.grouped)
            if let problem = model.problem {
                Text(problem)
                    .foregroundStyle(.red)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 20)
                    .textSelection(.enabled)
            }
            HStack {
                Spacer()
                Button(tr("Cancel"), role: .cancel) {
                    model.close()
                    model.dismiss()
                }
                .keyboardShortcut(.cancelAction)
                Button(tr("Save")) { Task { await model.save() } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(model.saving)
            }
            .padding(16)
        }
        .frame(width: 480)
        .onDisappear { model.close() }
        // A certificate the servers wait on shows over the sheet.
        .sheet(
            item: Binding(
                get: { model.certificate }, set: { if $0 == nil { model.certificate?.cancel() } })
        ) { CertificateSheet(question: $0) }
    }
}

/// The three fields of one server.
private struct GroupFields: View {
    let group: TypedServerGroupData
    @Binding var url: String
    @Binding var user: String
    @Binding var password: String

    var body: some View {
        TextField(group.urlTitle, text: $url)
            .textContentType(.URL)
            .autocorrectionDisabled()
        TextField(group.userTitle, text: $user)
            .autocorrectionDisabled()
        SecureField(group.passwordTitle, text: $password)
    }
}
