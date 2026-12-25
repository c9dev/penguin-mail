import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What the first run shows in the main window until an account exists:
/// the same providers as the sheet, which a choice opens.
public struct Welcome: View {
    let mail: PenguinMail
    let open: (AccountSetup.Opening) -> Void
    @State private var page: PickPage?

    public init(mail: PenguinMail, open: @escaping (AccountSetup.Opening) -> Void) {
        self.mail = mail
        self.open = open
    }

    public var body: some View {
        Group {
            if let page {
                PickView(
                    page: page, tile: { open(.tile($0)) },
                    byHand: { open(.byHand($0)) }
                )
                .frame(maxWidth: 560)
            } else {
                ProgressView()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .task { page = try? await mail.welcome() }
    }
}
