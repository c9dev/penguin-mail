import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Step one: the address. Enter continues.
struct AddressPage: View {
    @Bindable var setup: AccountSetup
    @FocusState private var focused: Bool

    var body: some View {
        VStack(spacing: 14) {
            Text(tr("Your email address")).font(.title2.weight(.semibold))
            Text(tr("Penguin Mail finds the servers for you."))
                .foregroundStyle(.secondary)
            Form {
                TextField(tr("Email Address"), text: $setup.address)
                    .textContentType(.emailAddress)
                    .autocorrectionDisabled()
                    .focused($focused)
                    .onSubmit { Task { await setup.look() } }
            }
            .formStyle(.grouped)
            .scrollDisabled(true)
            .frame(height: 90)
            if let said = setup.said {
                Text(said)
                    .foregroundStyle(.red)
                    .multilineTextAlignment(.center)
                    .accessibilityAddTraits(.updatesFrequently)
            }
            if let suggestion = setup.suggestion {
                HStack {
                    Text(suggestion.line)
                    Spacer()
                    Button(tr("Use This Address")) { setup.takeSuggestion() }
                }
                .padding(10)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
            }
            Spacer(minLength: 0)
            Button(tr("Continue")) { Task { await setup.look() } }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .keyboardShortcut(.defaultAction)
                .disabled(setup.address.isEmpty || setup.isWorking)
            Button(tr("Enter Server Settings")) { Task { await setup.enterServerSettings() } }
                .disabled(setup.isWorking)
        }
        .padding(24)
        .onAppear { focused = true }
    }
}

/// The page that shows while a lookup takes more than a moment.
struct LookupPage: View {
    let title: String

    var body: some View {
        VStack(spacing: 14) {
            Spacer()
            ProgressView()
            Text(title).font(.title3.weight(.semibold))
            Text(tr("Only the domain leaves this computer, never your full address."))
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            Spacer()
        }
        .padding(24)
        .accessibilityElement(children: .combine)
    }
}

/// A provider that lets no other mail app in.
struct ClosedPage: View {
    let advice: AccountSetup.ClosedAdvice
    let anotherAddress: () -> Void
    let anotherProvider: () -> Void
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(spacing: 14) {
            StampView(stamp: advice.stamp, size: 48)
            Text(advice.title).font(.title2.weight(.semibold))
            Text(advice.body)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            if let link = advice.link, let url = URL(string: link.url) {
                Button(link.label) { openURL(url) }
            }
            Spacer(minLength: 0)
            VStack(spacing: 0) {
                row(tr("Use another address"), tr("Change the address and look it up again"), anotherAddress)
                Divider()
                row(tr("Choose another provider"), tr("Back to the list"), anotherProvider)
            }
        }
        .padding(24)
    }

    private func row(_ title: String, _ subtitle: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack {
                VStack(alignment: .leading) {
                    Text(title)
                    Text(subtitle).font(.caption).foregroundStyle(.secondary)
                }
                Spacer()
                Image(systemName: "chevron.right").foregroundStyle(.tertiary)
            }
            .padding(.vertical, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}
