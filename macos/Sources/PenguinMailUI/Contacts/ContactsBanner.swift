import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The banner over Contacts while the People API is off in the person's
/// Google project. Rust words it; the first press opens the page that turns
/// the API on, the next asks Google again.
struct ContactsBanner: View {
    let model: ContactsModel

    var body: some View {
        if model.banner != nil {
            let words = model.bannerWords
            HStack(spacing: 10) {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.yellow)
                Text(words.title)
                Spacer()
                Button(model.bannerOpened ? words.again : words.open) {
                    Task { await model.pressBanner() }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(.bar)
        }
    }
}
