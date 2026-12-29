import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The ways to sign in to Gmail on this Mac.
struct RoutesPage: View {
    let setup: AccountSetup
    let page: PenguinMailFFI.RoutesPage

    var body: some View {
        VStack(spacing: 14) {
            Text(page.title).font(.title2.weight(.semibold)).multilineTextAlignment(.center)
            RouteRows(setup: setup, rows: page.rows)
            Spacer(minLength: 0)
            Text(page.footer).font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
        }
        .padding(24)
    }
}

/// The ways to go on, one a row.
struct RouteRows: View {
    let setup: AccountSetup
    let rows: [RouteRowData]

    var body: some View {
        VStack(spacing: 10) {
            ForEach(rows, id: \.route) { row in
                Button { Task { await setup.choose(route: row.route) } } label: {
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            HStack {
                                Text(row.title).font(.headline)
                                if row.recommended {
                                    Text(tr("Recommended"))
                                        .font(.caption2.weight(.semibold))
                                        .padding(.horizontal, 6)
                                        .padding(.vertical, 2)
                                        .background(Color.accentColor.opacity(0.18), in: Capsule())
                                }
                            }
                            if !row.subtitle.isEmpty {
                                Text(row.subtitle)
                                    .font(.callout)
                                    .foregroundStyle(.secondary)
                                    .multilineTextAlignment(.leading)
                            }
                        }
                        Spacer()
                        Image(systemName: "chevron.right").foregroundStyle(.tertiary)
                    }
                    .padding(12)
                    .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityElement(children: .combine)
            }
        }
    }
}
