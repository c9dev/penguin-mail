import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// What an import of keys or certificates did, in Rust's words: a heading,
/// a line about what to do next, a row for each key up to the six Rust
/// shows, and Try Again when a passphrase may be typed again.
struct KeyImportSheet: View {
    let model: KeyImportModel
    let report: ImportReportData
    /// Try Again is running.
    var busy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(report.heading).font(.headline)
            Text(report.body)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            if !report.lines.isEmpty || report.more != nil {
                VStack(spacing: 0) {
                    ForEach(Array(report.lines.enumerated()), id: \.offset) { index, line in
                        if index > 0 { Divider() }
                        row(line)
                    }
                    if let more = report.more {
                        Divider()
                        Text(more)
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(10)
                    }
                }
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
            }
            HStack {
                Spacer()
                if report.retry {
                    if busy { ProgressView().controlSize(.small) }
                    Button(tr("Close")) { model.dismissReport() }
                        .keyboardShortcut(.cancelAction)
                        .disabled(busy)
                    Button(tr("Try Again")) { Task { await model.retry() } }
                        .keyboardShortcut(.defaultAction)
                        .disabled(busy)
                } else {
                    Button(tr("Close")) { model.dismissReport() }
                        .keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(20)
        .frame(width: 440)
        // Escape closes the report whichever buttons it has, as GTK's close
        // response does; a Try Again that is running is not interrupted.
        .onExitCommand { if !busy { model.dismissReport() } }
    }

    private func row(_ line: ImportLineData) -> some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                Text(line.title)
                if let subtitle = line.subtitle {
                    Text(subtitle).font(.caption).foregroundStyle(.secondary)
                }
            }
            Spacer()
            Text(line.status).font(.caption).foregroundStyle(.secondary)
        }
        .padding(10)
        .accessibilityElement(children: .combine)
    }
}
