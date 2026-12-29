import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The Add Account sheet: one page at a time, Back and Cancel above it.
public struct AddAccountSheet: View {
    let setup: AccountSetup
    /// Asks the person for the Google key file.
    let chooseKeyFile: () async -> URL?

    public init(setup: AccountSetup, chooseKeyFile: @escaping () async -> URL? = { nil }) {
        self.setup = setup
        self.chooseKeyFile = chooseKeyFile
    }

    public var body: some View {
        page
        .frame(width: Self.size.width, height: Self.size.height)
        // A certificate the sign-in waits on shows over the sheet.
        .sheet(
            item: Binding(
                get: { setup.certificate }, set: { if $0 == nil { setup.certificate?.cancel() } })
        ) { CertificateSheet(question: $0) }
    }

    static let size = CGSize(width: 560, height: 640)

    /// What the sheet holds, at the height it needs.
    var page: some View {
        VStack(spacing: 0) {
            HStack {
                if showsBack {
                    Button { setup.back() } label: {
                        Label(tr("Back"), systemImage: "chevron.left")
                    }
                }
                Spacer()
                Button(tr("Cancel")) { setup.finished() }
                    .keyboardShortcut(.cancelAction)
            }
            .padding([.top, .horizontal], 14)
            content
        }
    }

    private var showsBack: Bool {
        switch setup.page {
        // The calendar page is for one account; nothing lies under it.
        case .pick, .added, .consent: false
        case .address, .password, .closed, .servers, .exchange, .calendar, .routes, .appPassword,
            .own, .browser:
            true
        }
    }

    @ViewBuilder private var content: some View {
        if setup.lookingShown {
            LookupPage(title: setup.lookupTitle)
        } else {
            switch setup.page {
            case .pick(let pick):
                PickView(
                    page: pick, tile: { kind in Task { await setup.chooseProvider(kind) } },
                    byHand: { setup.chooseByHand($0) })
            case .address:
                AddressPage(setup: setup)
            case .password(let page):
                PasswordPage(setup: setup, page: page)
            case .closed(let advice):
                ClosedPage(
                    advice: advice, anotherAddress: { setup.back() },
                    anotherProvider: { setup.backToProviders() })
            case .added:
                AddedPage(setup: setup)
            case .servers:
                ServerSettingsPage(setup: setup)
            case .exchange:
                ExchangePage(setup: setup)
            case .calendar:
                CalendarPage(setup: setup)
            case .routes(let routes):
                RoutesPage(setup: setup, page: routes)
            case .appPassword:
                AppPasswordPage(setup: setup)
            case .own(let page):
                OwnProjectPage(setup: setup, page: page, chooseFile: chooseKeyFile)
            case .browser(let page):
                BrowserPage(setup: setup, page: page) { Task { await setup.tryBrowserAgain() } }
            case .consent(let page):
                ConsentPage(setup: setup, page: page)
            }
        }
    }
}
