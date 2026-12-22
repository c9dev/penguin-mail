import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Signing in to Gmail with an app password: the three steps, the entry,
/// and what to try when Google's page says no. Signing an account in again,
/// the page says why a new app password is needed and keeps the address.
struct AppPasswordPage: View {
    @Bindable var setup: AccountSetup
    @Environment(\.openURL) private var openURL

    var body: some View {
        ScrollView {
            VStack(spacing: 14) {
                Text(tr("Sign in with an app password"))
                    .font(.title2.weight(.semibold))
                    .multilineTextAlignment(.center)
                Text(
                    tr(
                        "Google gives each app its own password. You make one in your Google account and paste it here. Your Google password stays with Google."
                    )
                )
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                if setup.signingAgain {
                    AppPasswordAgainLine()
                }
                VStack(alignment: .leading, spacing: 12) {
                    step(
                        1, tr("Turn on 2-Step Verification, if it isn't on yet."),
                        link: (tr("Open 2-Step Verification"), setup.appPasswordLinks.twoStep))
                    step(
                        2, tr("Make an app password. Name it Penguin Mail."),
                        link: (tr("Open App passwords"), setup.appPasswordLinks.appPasswords))
                    step(
                        3,
                        tr(
                            "Copy the 16 letters Google shows and paste them below. Google shows them only once."
                        ), link: nil)
                }
                Form {
                    TextField(tr("Email Address"), text: $setup.appPasswordAddress)
                        .textContentType(.emailAddress)
                        // The account signing in again keeps its address.
                        .disabled(setup.signingAgain)
                    SecureField(tr("App password"), text: $setup.appPassword)
                        .onSubmit { Task { await setup.signInWithAppPassword() } }
                }
                .formStyle(.grouped)
                .scrollDisabled(true)
                .frame(height: 100)
                if let note = setup.appPasswordNote {
                    Text(note).font(.callout).foregroundStyle(.secondary)
                }
                if let failure = setup.appPasswordFailure {
                    VStack(spacing: 8) {
                        Text(failure.words).foregroundStyle(.red).multilineTextAlignment(.center)
                        HStack {
                            ForEach(failure.actions, id: \.action) { button in
                                Button(button.label) { Task { await setup.press(button.action) } }
                            }
                        }
                    }
                }
                AppPasswordHelp(anotherWay: setup.signingAgain ? nil : { setup.back() })
                HStack {
                    if setup.isWorking { ProgressView().controlSize(.small) }
                    Button(tr("Sign In")) { Task { await setup.signInWithAppPassword() } }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.large)
                        .keyboardShortcut(.defaultAction)
                        .disabled(!setup.canSignInWithAppPassword)
                }
            }
            .padding(24)
        }
    }

    private func step(_ number: Int, _ text: String, link: (String, String)?) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Text("\(number)")
                .font(.callout.monospacedDigit().weight(.semibold))
                .frame(width: 22, height: 22)
                .background(.quaternary, in: Circle())
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(text)
                if let (label, address) = link, let url = URL(string: address) {
                    Button(label) { openURL(url) }.buttonStyle(.link)
                }
            }
        }
        .accessibilityElement(children: .contain)
    }
}

/// Said over the steps when an account signs in again.
struct AppPasswordAgainLine: View {
    var body: some View {
        Text(
            tr(
                "Changing your Google password removes your app passwords. Make a new one to keep getting mail."
            )
        )
        .font(.callout)
        .multilineTextAlignment(.center)
    }
}

/// Why Google's App passwords page may say the setting is not available,
/// and, for a new account, the way back to the other ways to sign in.
struct AppPasswordHelp: View {
    let anotherWay: (() -> Void)?
    @State var expanded = false

    var body: some View {
        DisclosureGroup(isExpanded: $expanded) {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(
                    [
                        tr("2-Step Verification is off for this account."),
                        tr("The account uses Advanced Protection."),
                        tr("A work or school admin turned app passwords off."),
                    ], id: \.self
                ) { line in
                    Label {
                        Text(line)
                    } icon: {
                        Text("•").accessibilityHidden(true)
                    }
                }
                if let anotherWay {
                    Button(tr("Use another way to sign in"), action: anotherWay)
                        .padding(.top, 4)
                }
            }
            .padding(.top, 6)
            .frame(maxWidth: .infinity, alignment: .leading)
        } label: {
            Text(tr("App passwords page says the setting isn't available?"))
        }
    }
}
