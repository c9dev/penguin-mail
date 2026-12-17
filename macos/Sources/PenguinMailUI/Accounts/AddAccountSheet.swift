import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The Add Account sheet: one page at a time, Back and Cancel above it.
public struct AddAccountSheet: View {
    let setup: AccountSetup

    public init(setup: AccountSetup) {
        self.setup = setup
    }

    public var body: some View {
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
        .frame(width: 560, height: 560)
    }

    private var showsBack: Bool {
        switch setup.page {
        case .pick, .added: false
        case .address, .password, .closed, .servers, .exchange, .calendar: true
        }
    }

    @ViewBuilder private var content: some View {
        if setup.lookingShown {
            LookupPage(title: setup.lookupTitle)
        } else {
            switch setup.page {
            case .pick(let pick):
                PickView(
                    page: pick, tile: { setup.chooseTile($0) },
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
            }
        }
    }
}
