import SwiftUI

/// A column's toolbar that arrives one frame after the column. A change of
/// space builds the new columns and their toolbar buttons in one turn of the
/// main thread, and nothing shows until the turn ends. The buttons are a
/// third of that turn in the Calendar and almost half in Mail, so the columns
/// go first and the buttons follow.
struct LateToolbar<Items: ToolbarContent>: ViewModifier {
    @ToolbarContentBuilder let items: () -> Items
    @State private var due = false

    func body(content: Content) -> some View {
        content
            .toolbar { if due { items() } }
            .task {
                // The task starts once the column has been laid out. The
                // wait lets that frame reach the screen before the buttons
                // take the main thread again.
                try? await Task.sleep(for: .milliseconds(30))
                due = true
            }
    }
}

extension View {
    /// The column's toolbar, one frame after the column.
    func lateToolbar<Items: ToolbarContent>(
        @ToolbarContentBuilder _ items: @escaping () -> Items
    ) -> some View {
        modifier(LateToolbar(items: items))
    }
}
