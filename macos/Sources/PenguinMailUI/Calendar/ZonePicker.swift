import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The time zone list: a search field over Rust's zones, a click on one
/// reads the event's times in it.
struct ZonePicker: View {
    let editor: EventEditorModel
    @Binding var shown: Bool
    @State private var search = ""
    @State private var zones: [FormZoneData] = []
    @State private var ticket = 0

    var body: some View {
        VStack(spacing: 6) {
            TextField(tr("Search"), text: $search)
                .textFieldStyle(.roundedBorder)
                .accessibilityLabel(tr("Search"))
            List(zones, id: \.id) { zone in
                Button {
                    editor.setZone(zone.id)
                    shown = false
                } label: {
                    HStack {
                        Text(zone.title)
                        Spacer()
                        if zone.id == editor.form.zone?.id { Image(systemName: "checkmark") }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            .frame(height: 220)
        }
        .padding(10)
        .frame(width: 280)
        .task(id: search) {
            let found = await editor.zones(search)
            zones = found
        }
        .onExitCommand { shown = false }
    }
}
