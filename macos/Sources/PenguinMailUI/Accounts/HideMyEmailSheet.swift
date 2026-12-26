import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Hide My Email: the addresses made so far, a form for a new one, and the
/// page that shows the address just made.
public struct HideMyEmailSheet: View {
    @Bindable var sheet: HideMyEmail
    let dismiss: () -> Void
    /// The address a delete waits on the person's answer for.
    @State private var deleting: Deleting?

    private enum Deleting: Identifiable {
        case plus(HiddenRow)
        case masked(MaskedRow)

        var id: String {
            switch self {
            case .plus(let row): row.address
            case .masked(let row): row.account.description + row.id
            }
        }

        var address: String {
            switch self {
            case .plus(let row): row.address
            case .masked(let row): row.address
            }
        }
    }

    public init(sheet: HideMyEmail, dismiss: @escaping () -> Void) {
        self.sheet = sheet
        self.dismiss = dismiss
    }

    public var body: some View {
        VStack(spacing: 0) {
            header
            Divider()
            Group {
                switch sheet.page {
                case .list: list
                case .form: form
                case .created(let address, let line): created(address, line)
                case .access(_, let heading, let body, _): access(heading, body)
                }
            }
            .frame(maxHeight: .infinity)
        }
        .frame(width: 520, height: 560)
        .overlay(alignment: .bottom) { toast }
        .task(id: sheet.toastTurn) {
            guard let line = sheet.toast else { return }
            Spoken.say(line)
            try? await Task.sleep(for: .seconds(4))
            guard !Task.isCancelled else { return }
            sheet.toast = nil
        }
        .confirmationDialog(
            tr("Delete Address?"), isPresented: Binding(
                get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
            presenting: deleting
        ) { target in
            Button(tr("Delete"), role: .destructive) {
                Task {
                    switch target {
                    case .plus(let row): await sheet.delete(row)
                    case .masked(let row): await sheet.delete(row)
                    }
                }
            }
        } message: { target in
            switch target {
            case .plus(let row):
                Text(
                    fill(
                        tr(
                            "Mail sent to {address} arrives in your inbox again, without the Hide My Email label. To stop that mail, turn the address off instead."
                        ), ["address": row.address]))
            case .masked(let row):
                Text(
                    fill(
                        tr("{address} stops working, and mail sent to it is dropped."),
                        ["address": row.address]))
            }
        }
    }

    // MARK: Header

    private var header: some View {
        HStack {
            if sheet.page != .list {
                Button { sheet.showList(); sheet.toast = nil } label: {
                    Label(tr("Back"), systemImage: "chevron.left")
                }
                .disabled({ if case .created = sheet.page { true } else { false } }())
            }
            Spacer()
            Text(title).font(.headline)
            Spacer()
            switch sheet.page {
            case .list:
                Button { sheet.showForm() } label: {
                    Label(tr("Create Address"), systemImage: "plus")
                }
                .labelStyle(.iconOnly)
                .help(tr("Create Address"))
                Button(tr("Done")) { dismiss() }
            case .created:
                Button(tr("Done")) { sheet.showList() }
                    .keyboardShortcut(.defaultAction)
            case .form:
                Button(tr("Create")) { Task { await sheet.create() } }
                    .buttonStyle(.borderedProminent)
                    .disabled(!sheet.canCreate)
            case .access:
                EmptyView()
            }
        }
        .padding(12)
    }

    private var title: String {
        switch sheet.page {
        case .list: tr("Hide My Email")
        case .form: tr("Create Address")
        case .created: tr("Address Created")
        case .access(_, let heading, _, _): heading
        }
    }

    // MARK: The list

    private var list: some View {
        Group {
            if let read = sheet.list {
                VStack(spacing: 0) {
                    Text(read.about)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .lineLimit(nil)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(16)
                    List {
                        Section {
                        ForEach(read.rows, id: \.address) { plus($0) }
                        ForEach(read.masked, id: \.id) { masked($0) }
                        ForEach(read.unread, id: \.account) { unread($0) }
                        if sheet.isLoading && !read.accounts.filter(\.masked).isEmpty {
                            HStack {
                                ProgressView().controlSize(.small)
                                Text(tr("Loading masked addresses…"))
                            }
                        }
                        if read.rows.isEmpty && read.masked.isEmpty && read.unread.isEmpty {
                            VStack(alignment: .leading) {
                                Text(tr("No addresses yet"))
                                Text(tr("Create one with the + button."))
                                    .font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        }
                    }
                }
            } else {
                ProgressView()
            }
        }
    }

    private func plus(_ row: HiddenRow) -> some View {
        addressRow(
            address: row.address, details: row.details, active: row.active,
            toggle: { active in Task { await sheet.set(row, active: active) } },
            delete: { deleting = .plus(row) })
    }

    private func masked(_ row: MaskedRow) -> some View {
        addressRow(
            address: row.address, details: row.details, active: row.active,
            toggle: { active in Task { await sheet.set(row, active: active) } },
            delete: { deleting = .masked(row) })
    }

    private func addressRow(
        address: String, details: String, active: Bool, toggle: @escaping (Bool) -> Void,
        delete: @escaping () -> Void
    ) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(address).textSelection(.enabled)
                Text(details).font(.caption).foregroundStyle(.secondary)
            }
            .opacity(active ? 1 : 0.55)
            Spacer()
            Button { sheet.copyAddress(address) } label: {
                Image(systemName: "doc.on.doc")
            }
            .buttonStyle(.borderless)
            .help(tr("Copy Address"))
            .accessibilityLabel(fill(tr("Copy {address}"), ["address": address]))
            Toggle(
                tr("Receive Mail"),
                isOn: Binding(get: { active }, set: { toggle($0) })
            )
            .labelsHidden()
            .toggleStyle(.switch)
            .help(tr("Receive Mail"))
            .accessibilityLabel(fill(tr("Receive mail at {address}"), ["address": address]))
            Button(role: .destructive, action: delete) {
                Image(systemName: "trash")
            }
            .buttonStyle(.borderless)
            .help(tr("Delete Address"))
            .accessibilityLabel(fill(tr("Delete {address}"), ["address": address]))
        }
    }

    private func unread(_ row: UnreadRow) -> some View {
        HStack {
            Label(row.line, systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
            Spacer()
            Button(tr("Try Again")) { Task { await sheet.load() } }
        }
    }

    // MARK: The form

    private var form: some View {
        Form {
            if let accounts = sheet.list?.accounts, accounts.count > 1 {
                Picker(tr("Account"), selection: $sheet.accountID) {
                    ForEach(accounts, id: \.id) { Text($0.email).tag($0.id) }
                }
            }
            if sheet.asksForSite {
                TextField(tr("Website"), text: $sheet.site)
            }
            TextField(tr("Where Did You Use It?"), text: $sheet.note)
                .onSubmit { Task { await sheet.create() } }
            Text(
                sheet.asksForSite
                    ? tr(
                        "Your provider makes a new address that delivers to you. Give it to one site only."
                    )
                    : tr(
                        "You get a new address that ends in your own, such as name+kite.fern482@gmail.com. Give it to one site only."
                    )
            )
            .font(.callout)
            .foregroundStyle(.secondary)
        }
        .formStyle(.grouped)
    }

    // MARK: The new address, and Grant Access

    private func created(_ address: String, _ line: String) -> some View {
        VStack(spacing: 14) {
            Spacer()
            Text(tr("Your New Address")).font(.title2.weight(.semibold))
            Text(address)
                .font(.title3.monospaced())
                .textSelection(.enabled)
                .multilineTextAlignment(.center)
            Button(tr("Copy")) { sheet.copyAddress(address) }
            Text(line).foregroundStyle(.secondary).multilineTextAlignment(.center)
            Spacer()
        }
        .padding(24)
    }

    private func access(_ heading: String, _ body: String) -> some View {
        VStack(spacing: 14) {
            Spacer()
            Image(systemName: "paperplane").font(.largeTitle).foregroundStyle(.secondary)
            Text(heading).font(.title2.weight(.semibold))
            Text(body).foregroundStyle(.secondary).multilineTextAlignment(.center)
            Button(tr("Grant Access")) { sheet.grantAccess() }
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.defaultAction)
            Spacer()
        }
        .padding(24)
    }

    // MARK: Toast

    @ViewBuilder private var toast: some View {
        if let line = sheet.toast {
            Text(line)
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(.regularMaterial, in: Capsule())
                .shadow(radius: 2)
                .padding(.bottom, 16)
                .accessibilityAddTraits(.updatesFrequently)
                .transition(.opacity)
        }
    }
}
