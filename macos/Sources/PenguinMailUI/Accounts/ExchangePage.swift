import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// An Exchange server, with its address suggested from the email address
/// until the person types one.
struct ExchangePage: View {
    @Bindable var setup: AccountSetup

    var body: some View {
        VStack(spacing: 14) {
            Text(setup.signingAgain ? tr("Sign In Again") : tr("Exchange Server"))
                .font(.title2.weight(.semibold))
            Form {
                TextField(tr("Email Address"), text: $setup.exchange.email)
                    .textContentType(.emailAddress)
                    .disabled(setup.signingAgain)
                    .onChange(of: setup.exchange.email) { Task { await setup.exchangeChanged() } }
                TextField(
                    tr("Server"),
                    text: Binding(
                        get: { setup.exchange.server }, set: { setup.typedExchangeServer($0) })
                )
                .disabled(setup.signingAgain)
                TextField(tr("User Name"), text: $setup.exchange.user)
                    .disabled(setup.signingAgain)
                SecureField(tr("Password"), text: $setup.exchange.password)
                    .onChange(of: setup.exchange.password) { Task { await setup.exchangeChanged() } }
                    .onSubmit { Task { await setup.addExchange() } }
            }
            .formStyle(.grouped)
            if let problem = setup.addProblem {
                Text(problem).foregroundStyle(.red).multilineTextAlignment(.center)
            }
            HStack {
                if setup.isWorking { ProgressView().controlSize(.small) }
                Button(setup.isWorking ? tr("Signing In…") : tr("Sign In")) {
                    Task { await setup.addExchange() }
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .keyboardShortcut(.defaultAction)
                .disabled(!setup.canAdd)
            }
        }
        .padding(24)
    }
}

/// A CalDAV calendar with no mail behind it.
struct CalendarPage: View {
    @Bindable var setup: AccountSetup

    var body: some View {
        VStack(spacing: 14) {
            Text(setup.signingAgain ? tr("Sign In Again") : tr("Add a calendar without mail"))
                .font(.title2.weight(.semibold))
            Form {
                TextField(tr("Server"), text: $setup.calendar.server)
                    .disabled(setup.signingAgain)
                    .onChange(of: setup.calendar.server) { Task { await setup.calendarChanged() } }
                TextField(tr("User Name"), text: $setup.calendar.user)
                    .disabled(setup.signingAgain)
                    .onChange(of: setup.calendar.user) { Task { await setup.calendarChanged() } }
                SecureField(tr("Password"), text: $setup.calendar.password)
                    .onChange(of: setup.calendar.password) { Task { await setup.calendarChanged() } }
                    .onSubmit { Task { await setup.addCalendar() } }
            }
            .formStyle(.grouped)
            if let problem = setup.addProblem {
                Text(problem).foregroundStyle(.red).multilineTextAlignment(.center)
            }
            HStack {
                if setup.isWorking { ProgressView().controlSize(.small) }
                Button(setup.isWorking ? tr("Signing In…") : tr("Sign In")) {
                    Task { await setup.addCalendar() }
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .keyboardShortcut(.defaultAction)
                .disabled(!setup.canAdd)
            }
        }
        .padding(24)
    }
}
