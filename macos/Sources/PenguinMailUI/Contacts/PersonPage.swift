import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// A person's page, as Contacts.app's card: the face and name at the top,
/// the buttons, then Rust's sections in the order Rust gave them, and last
/// what this computer knows. Rust words and orders everything; the mail and
/// key lines arrive after the page and say so until they do.
struct PersonPage: View {
    let page: PersonPageData
    let model: ContactsModel
    let palette: [String]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                header
                if let hint = page.hint {
                    Text(hint).font(.callout).foregroundStyle(.secondary)
                }
                ForEach(Array(page.sections.enumerated()), id: \.offset) { _, section in
                    PageSection(section: section, model: model, writeFrom: page.actions.writeFrom)
                }
                local
            }
            .padding(24)
            .frame(maxWidth: 560, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .sheet(
            isPresented: Binding(
                get: { model.viewingPhoto != nil }, set: { if !$0 { model.viewingPhoto = nil } })
        ) {
            if let face = model.viewingPhoto {
                ViewPhotoSheet(face: face, name: page.name) { model.viewingPhoto = nil }
            }
        }
    }

    /// The sections' titles, in the order the page draws them.
    var sectionTitles: [String] { page.sections.map(\.title) }

    private var header: some View {
        HStack(alignment: .top, spacing: 16) {
            face
            VStack(alignment: .leading, spacing: 6) {
                Text(page.name).font(.title2.weight(.semibold)).textSelection(.enabled)
                Text(page.email).foregroundStyle(.secondary).textSelection(.enabled)
                if !page.accounts.isEmpty {
                    HStack(spacing: 4) {
                        ForEach(page.accounts, id: \.account) { chip in
                            AccountChip(chip: chip, palette: palette)
                        }
                    }
                }
                HStack {
                    Button(tr("New Message")) { model.newMessage(page) }
                    Button(tr("All Their Mail")) { model.allTheirMail(page) }
                    if let edit = page.actions.edit {
                        Button(tr("Edit")) { model.edit(edit) }
                    }
                    Button(page.actions.vip.title) { Task { await model.toggleVIP() } }
                        .help(page.actions.vip.tip)
                }
                .padding(.top, 4)
            }
        }
    }

    /// The face. A photo opens large from a click or the keyboard.
    @ViewBuilder private var face: some View {
        let avatar = ContactAvatar(face: page.face, palette: palette, size: 88)
        if page.face.file != nil {
            Button { model.viewingPhoto = page.face } label: { avatar }
                .buttonStyle(.plain)
                .accessibilityLabel(tr("View Photo"))
        } else {
            avatar
        }
    }

    /// What this computer knows: the OpenPGP key and the remote images
    /// switch. Both wait for their reads, and say so.
    private var local: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(page.local.title)
                .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                .accessibilityAddTraits(.isHeader)
            if page.keyPending {
                ProgressView().controlSize(.small)
                    .accessibilityLabel(tr("Reading the key"))
            } else {
                PageLine(line: page.local.key, model: model, writeFrom: page.actions.writeFrom)
            }
            HStack {
                VStack(alignment: .leading, spacing: 1) {
                    Text(page.local.images.title)
                    Text(page.local.images.sub).font(.caption).foregroundStyle(.secondary)
                }
                Spacer()
                Toggle(
                    "",
                    isOn: Binding(
                        get: { page.local.images.on },
                        set: { on in Task { await model.images(on) } })
                )
                .labelsHidden()
                .toggleStyle(.switch)
                .disabled(page.keyPending)
                .accessibilityLabel(page.local.images.spoken)
            }
        }
    }
}
