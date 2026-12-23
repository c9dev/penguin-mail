import PenguinMailFFI
import PenguinMailModel
import SwiftUI

/// Guests and the video call: an Add guests field with the composer's
/// suggestions under it, a row per guest, and the call's switch. Rust words
/// each row and says which are locked; this draws them.
struct EditorGuestsSections: View {
    @Environment(\.accent) private var accent
    @Bindable var editor: EventEditorModel
    @FocusState private var typing: Bool

    private var form: EventFormData { editor.form }
    private var locked: Bool { form.locked.contains(.guests) }

    var body: some View {
        Section(tr("Guests")) {
            VStack(alignment: .leading, spacing: 4) {
                TextField(tr("Add guests"), text: $editor.guests)
                    .focused($typing)
                    .disabled(locked)
                    .onSubmit {
                        if let chosen = editor.chosen, editor.suggestions.indices.contains(chosen) {
                            Task { await editor.pick(chosen) }
                        } else {
                            Task { await editor.addGuests() }
                        }
                    }
                    .onKeyPress(.downArrow) {
                        editor.step(1)
                        return .handled
                    }
                    .onKeyPress(.upArrow) {
                        editor.step(-1)
                        return .handled
                    }
                    .onKeyPress(.escape) {
                        guard !editor.suggestions.isEmpty else { return .ignored }
                        editor.closeSuggestions()
                        return .handled
                    }
                    .onChange(of: typing) {
                        if !typing { Task { await editor.addGuests() } }
                    }
                    .accessibilityLabel(tr("Add guests"))
                if let wrong = editor.guestsWrong {
                    Text(wrong).font(.caption).foregroundStyle(.red)
                }
                ForEach(Array(editor.suggestions.enumerated()), id: \.offset) { index, suggestion in
                    Button {
                        Task { await editor.pick(index) }
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 0) {
                                Text(suggestion.name ?? suggestion.email)
                                if suggestion.name != nil {
                                    Text(suggestion.email).font(.caption).foregroundStyle(.secondary)
                                }
                            }
                            Spacer()
                            if !suggestion.cue.isEmpty {
                                Text(suggestion.cue).font(.caption2).foregroundStyle(.secondary)
                            }
                        }
                        .padding(.vertical, 2).padding(.horizontal, 4)
                        .background(editor.chosen == index ? accent.opacity(0.18) : .clear)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(suggestion.spoken)
                }
            }
            ForEach(Array(form.guests.enumerated()), id: \.offset) { index, guest in
                HStack {
                    VStack(alignment: .leading, spacing: 0) {
                        Text(guest.name)
                        Text(guest.detail).font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if let remove = guest.removeTitle, !locked {
                        Button {
                            editor.removeGuest(index)
                        } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(remove)
                    }
                }
                .accessibilityElement(children: .contain)
            }
        }
        if let video = form.video {
            Section(tr("Video Call")) {
                if let link = video.link {
                    LabeledContent(video.title) {
                        Text(link).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                            .truncationMode(.middle)
                    }
                } else {
                    Toggle(
                        video.title,
                        isOn: Binding(get: { video.on }, set: { editor.setVideoCall($0) })
                    )
                    .disabled(!video.enabled)
                }
            }
        }
    }
}
