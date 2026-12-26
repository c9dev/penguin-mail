import SwiftUI

extension View {
    /// As high as it needs up to `height`, and past that it scrolls. A sheet
    /// or a popover whose rows have no limit would otherwise outgrow the
    /// screen, with its buttons off the edge.
    func scrolls(past height: CGFloat) -> some View {
        ScrollView { self }
            .scrollBounceBehavior(.basedOnSize)
            .frame(maxHeight: height)
            .fixedSize(horizontal: false, vertical: true)
    }
}
