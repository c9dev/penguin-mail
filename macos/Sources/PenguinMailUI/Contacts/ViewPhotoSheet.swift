import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The person's photo at a large size, in a sheet that Escape or Done puts
/// away. Rust names the file; ImageIO reads it.
struct ViewPhotoSheet: View {
    let face: ContactFaceData
    let name: String
    let done: () -> Void
    @State private var photo: CGImage?

    var body: some View {
        VStack(spacing: 12) {
            Group {
                if let photo {
                    Image(decorative: photo, scale: 1).resizable().scaledToFit()
                } else {
                    ProgressView()
                }
            }
            .frame(width: 420, height: 420)
            .accessibilityLabel(name)
            Button(tr("Done"), action: done).keyboardShortcut(.cancelAction)
        }
        .padding(20)
        .task { photo = await ContactAvatar.read(face.file, size: 840) }
    }
}
