import SwiftUI

struct SettingsView: View {
    @Bindable var settings: AppSettings
    let speech: SpeechEngine
    let updater: Updater
    let commands: VoiceCommands

    var body: some View {
        TabView(selection: $tab) {
            Tab("General", systemImage: "gearshape", value: .general) { general }
            Tab("Dictionary", systemImage: "character.book.closed", value: .dictionary) { dictionary }
            Tab("Voice Commands", systemImage: "command", value: .commands) {
                Form { VoiceCommandsSection(commands: commands, hotkey: settings.hotkey) }.formStyle(.grouped)
            }
            .badge(tab == .commands ? 0 : commands.unseenLearned)
            Tab("Agents", systemImage: "point.3.connected.trianglepath.dotted", value: .agents) {
                Form { AgentsSection() }.formStyle(.grouped)
            }
        }
        .frame(width: 540, height: 560)
        // Edit on the overlay opens the command's editor here.
        .onChange(of: commands.editRequest, initial: true) { if commands.editRequest != nil { tab = .commands } }
    }

    enum Pane: Hashable { case general, dictionary, commands, agents }
    @State private var tab = Pane.general

    private var general: some View {
        Form {
            Section {
                Picker("Hotkey", selection: $settings.hotkey) {
                    ForEach(Hotkey.allCases) { Text(verbatim: $0.label).tag($0) }
                }
                Picker("Language", selection: $settings.localeIdentifier) {
                    ForEach(localeChoices, id: \.identifier) { locale in
                        Text(verbatim: Locale.current.localizedString(forIdentifier: locale.identifier) ?? locale.identifier)
                            .tag(locale.identifier)
                    }
                }
                Toggle("Play sounds", isOn: $settings.playSounds)
            } header: {
                Text("Dictation")
            } footer: {
                Text(verbatim: speech.statusDescription + "\n" + String(localized: "Dictation runs entirely on this Mac. If pressing fn opens the emoji picker or starts macOS dictation, set System Settings › Keyboard › “Press 🌐 key to” to “Do Nothing”."))
            }

            Section {
                Picker("When a call starts", selection: $settings.meetingMode) {
                    ForEach(MeetingMode.allCases) { Text(verbatim: $0.label).tag($0) }
                }
                Toggle(isOn: $settings.autoCaptions) {
                    Text("Turn on captions in browser calls")
                    Text("Google Meet's captions show who is talking, so transcripts get names. Only you see them.")
                }
            } header: {
                Text("Meetings")
            } footer: {
                Text("Earshot detects calls in Zoom, Teams, FaceTime, Slack, Google Meet and others. Your mic and the call audio are transcribed on this Mac; Claude writes the notes. Recording laws vary — tell participants you're taking notes.")
            }

            if updater.isEnabled {
                Section {
                    LabeledContent("Version") {
                        Text(verbatim: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "")
                    }
                    Button("Check for Updates…") { updater.check() }
                } header: {
                    Text("Updates")
                }
            }
        }
        .formStyle(.grouped)
    }

    private var dictionary: some View {
        Form {
            Section {
                TextEditor(text: $settings.dictionaryText)
                    .font(.body.monospaced())
                    .frame(minHeight: 360)
            } footer: {
                Text("One word or phrase per line: names, jargon, product terms. Used for recognition and spelling. To fix a word that keeps coming out wrong, write “Basha -> Basia”.")
            }
        }
        .formStyle(.grouped)
    }

    /// Keeps the current selection visible even before the supported list has loaded.
    private var localeChoices: [Locale] {
        let current = Locale(identifier: settings.localeIdentifier)
        let supported = speech.supportedLocales
        return supported.contains { $0.identifier == current.identifier } ? supported : [current] + supported
    }
}
