import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The boarding pass codes of a flight, on white squares with the quiet
/// zone a scanner needs, drawn from the modules Rust worked out.
struct PassSheet: View {
    let pass: PassSheetData
    let close: () -> Void

    var body: some View {
        VStack(spacing: 16) {
            Text(tr("Boarding Pass")).font(.title3)
            VStack(spacing: 16) {
                ForEach(Array(pass.legs.enumerated()), id: \.offset) { _, leg in
                    VStack(spacing: 6) {
                        PassCode(leg: leg, quiet: pass.quiet)
                        Text(leg.name).font(.headline)
                    }
                }
            }
            .scrolls(past: 480)
            Button(tr("Close"), action: close).keyboardShortcut(.cancelAction)
        }
        .padding(20)
    }
}

/// One code, square, as many points a module as fit.
struct PassCode: View {
    let leg: PassLegData
    let quiet: Int

    var body: some View {
        let side = Int(leg.width) + 2 * quiet
        let cell = max(260 / side, 3)
        Canvas { context, _ in
            context.fill(
                Path(CGRect(x: 0, y: 0, width: side * cell, height: side * cell)), with: .color(.white))
            for (index, dark) in leg.modules.enumerated() where dark {
                let x = (index % Int(leg.width) + quiet) * cell
                let y = (index / Int(leg.width) + quiet) * cell
                context.fill(Path(CGRect(x: x, y: y, width: cell, height: cell)), with: .color(.black))
            }
        }
        .frame(width: CGFloat(side * cell), height: CGFloat(side * cell))
        .accessibilityLabel(leg.label)
    }
}

/// Which calendar a booking goes on, when the account has several.
struct CalendarChoiceSheet: View {
    let choice: CalendarChoice
    let add: (AddTargetData) -> Void
    let cancel: () -> Void
    @State private var chosen = 0

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(tr("Add to Calendar")).font(.title3)
            Picker(tr("Calendar to add to"), selection: $chosen) {
                ForEach(Array(choice.targets.enumerated()), id: \.offset) { index, target in
                    Text(target.label).tag(index)
                }
            }
            HStack {
                Spacer()
                Button(tr("Cancel"), action: cancel).keyboardShortcut(.cancelAction)
                Button(tr("Add")) { add(choice.targets[min(chosen, choice.targets.count - 1)]) }
                    .keyboardShortcut(.defaultAction).seasonFilled()
            }
        }
        .padding(20)
        .frame(minWidth: 320)
        .onAppear { chosen = choice.targets.firstIndex { $0.primary } ?? 0 }
    }
}
