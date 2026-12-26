import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// The review of a server certificate the system does not trust. The facts
/// can be selected, the fingerprint is monospaced, and Cancel is the
/// default answer.
public struct CertificateSheet: View {
    let question: CertificateQuestion

    public init(question: CertificateQuestion) {
        self.question = question
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Label(question.review.heading, systemImage: "exclamationmark.shield")
                .font(.title3.weight(.semibold))
            Text(question.review.body).foregroundStyle(.secondary)
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(Array(question.review.rows.enumerated()), id: \.offset) { _, row in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(row.label).font(.caption).foregroundStyle(.secondary)
                            Text(row.value)
                                .font(row.fingerprint ? .system(.body, design: .monospaced) : .body)
                                .textSelection(.enabled)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
            }
            .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: 8))
            .frame(maxHeight: 320)
            HStack {
                Spacer()
                Button(tr("Accept This Certificate"), role: .destructive) { question.accept() }
                Button(tr("Cancel")) { question.cancel() }
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 460)
        .interactiveDismissDisabled()
    }
}
