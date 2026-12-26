import PenguinMailFFI
import PenguinMailModel
import SwiftUI
import UniformTypeIdentifiers

/// The form that makes or changes a contact. Rust opens it with the
/// sections and words; the person types; Save hands the values back, and
/// Rust writes only what changed, or says why it will not.
struct ContactForm: View {
    let form: ContactFormModel
    let model: ContactsModel
    let palette: [String]
    @State private var picking = false

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    Text(form.data.title).font(.title2.weight(.semibold))
                    Text(form.data.hint).font(.callout).foregroundStyle(.secondary)
                    if let none = form.data.noTargets {
                        Text(none).foregroundStyle(.red)
                    }
                    photo
                    identity
                    account
                    ForEach(Array(form.data.sections.enumerated()), id: \.offset) { _, section in
                        FormRows(form: form, section: section)
                    }
                    details
                    if let delete = form.data.delete {
                        Button(delete, role: .destructive) { model.deleteFormContact() }
                    }
                }
                // The fields stop taking text while a save runs, so nothing
                // typed after Save is thrown away by its answer.
                .disabled(form.saving)
                .padding(24)
                .frame(maxWidth: 560, alignment: .leading)
                .frame(maxWidth: .infinity)
            }
            bar
        }
        .fileImporter(isPresented: $picking, allowedContentTypes: [.image]) { result in
            if case .success(let url) = result {
                let access = url.startAccessingSecurityScopedResource()
                Task {
                    await form.pick(url)
                    if access { url.stopAccessingSecurityScopedResource() }
                }
            }
        }
        .sheet(isPresented: Binding(get: { form.crop != nil }, set: { if !$0 { form.cancelCrop() } })) {
            PhotoCropSheet(form: form)
        }
        .alert(
            form.refusal?.heading ?? "",
            isPresented: Binding(get: { form.refusal != nil }, set: { if !$0 { form.refusal = nil } }),
            presenting: form.refusal
        ) { words in
            Button(words.close, role: .cancel) { form.refusal = nil }
        } message: { words in
            Text(words.body)
        }
    }

    private var photo: some View {
        HStack(spacing: 14) {
            Group {
                if let face = form.newPhoto {
                    Image(decorative: face, scale: 1).resizable().scaledToFill()
                        .frame(width: 72, height: 72).clipShape(Circle())
                } else if form.hasPhoto, form.photoKept, let file = model.facePhoto {
                    ContactAvatar(face: file, palette: palette, size: 72)
                } else {
                    ContactAvatar(
                        face: ContactFaceData(file: nil, initials: initials, hue: 0), palette: palette, size: 72)
                }
            }
            .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 6) {
                Button(form.hasPhoto ? tr("Replace Photo") : tr("Add Photo")) { picking = true }
                if form.hasPhoto {
                    Button(tr("Remove Photo")) { form.removePhoto() }
                }
            }
        }
    }

    private var initials: String {
        let name = form.values.name.isEmpty ? form.values.emails.first ?? "" : form.values.name
        return String(name.split(separator: " ").prefix(2).compactMap(\.first)).uppercased()
    }

    private var identity: some View {
        VStack(alignment: .leading, spacing: 8) {
            TextField(tr("Full name"), text: Binding(get: { form.values.name }, set: { form.values.name = $0 }))
                .textFieldStyle(.roundedBorder).accessibilityLabel(tr("Name"))
            TextField(
                tr("Add organization"),
                text: Binding(get: { form.values.organization }, set: { form.values.organization = $0 })
            )
            .textFieldStyle(.roundedBorder).accessibilityLabel(tr("Organization"))
        }
    }

    /// For a new contact, where it is saved; for a saved one, which of the
    /// person's contacts this form changes.
    @ViewBuilder private var account: some View {
        if form.isNew, form.data.targets.count > 1 {
            Picker(
                tr("Save to"),
                selection: Binding(get: { form.target }, set: { form.target = $0 })
            ) {
                ForEach(Array(form.data.targets.enumerated()), id: \.offset) { index, chip in
                    Text(chip.full).tag(index)
                }
            }
            .fixedSize()
        } else if !form.isNew, form.data.others.count > 1, let editing = form.data.editing {
            Picker(
                tr("Which account"),
                selection: Binding(get: { editing }, set: { model.edit($0) })
            ) {
                ForEach(form.data.others, id: \.self) { key in
                    Text(model.accountName(key.account)).tag(key)
                }
            }
            .fixedSize()
        }
    }

    private var details: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(tr("Details"))
                .font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                .accessibilityAddTraits(.isHeader)
            TextField(
                tr("YYYY-MM-DD"),
                text: Binding(get: { form.values.birthday }, set: { form.values.birthday = $0 })
            )
            .textFieldStyle(.roundedBorder).accessibilityLabel(tr("Birthday"))
            TextField(
                tr("Notes"), text: Binding(get: { form.values.notes }, set: { form.values.notes = $0 }),
                axis: .vertical
            )
            .lineLimit(3...8)
            .textFieldStyle(.roundedBorder).accessibilityLabel(tr("Notes"))
        }
    }

    /// Cancel and Save, with Rust's refusal beside them.
    private var bar: some View {
        HStack {
            if let error = form.error {
                Text(error).font(.callout).foregroundStyle(.red).lineLimit(3)
                    .accessibilityLabel(error)
            } else if form.dirty {
                Text(tr("Unsaved changes")).font(.callout).foregroundStyle(.secondary)
            }
            Spacer()
            Button(tr("Cancel"), role: .cancel) { model.cancelForm() }
                .keyboardShortcut(.cancelAction)
                .disabled(form.saving)
            Button(tr("Save")) { Task { await model.saveForm() } }
                .keyboardShortcut(.defaultAction)
                .buttonStyle(.borderedProminent).seasonFilled()
                .disabled(!form.canSave)
        }
        .padding(.horizontal, 20).padding(.vertical, 10)
        .background(.bar)
    }
}
