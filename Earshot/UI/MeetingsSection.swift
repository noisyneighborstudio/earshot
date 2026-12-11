import AppKit
import SwiftUI
import UniformTypeIdentifiers
import os

// MARK: - Pure helpers

/// Filtering, naming and grouping for meeting lists (no UI; unit-tested in SidebarTests).
enum MeetingQuery {
    static func matches(_ meeting: Meeting, query: String) -> Bool {
        let query = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return true }
        return [meeting.title, meeting.platform, meeting.folder ?? "", meeting.summary ?? "", meeting.transcriptText]
            .contains { $0.localizedCaseInsensitiveContains(query) }
    }

    static func passes(_ meeting: Meeting, _ filter: MeetingFilter) -> Bool {
        switch filter {
        case .all: true
        case .starred: meeting.isStarred
        case .needsNotes: meeting.needsNotes
        case .folder(let name): meeting.folder == name
        }
    }

    static func apply(_ meetings: [Meeting], filter: MeetingFilter, query: String) -> [Meeting] {
        meetings.filter { passes($0, filter) && matches($0, query: query) }
    }

    static func openActionItems(_ meetings: [Meeting]) -> Int {
        meetings.reduce(0) { $0 + $1.actionItems.filter { !$0.done }.count }
    }

    static func count(_ meetings: [Meeting], inFolder folder: String) -> Int {
        meetings.filter { $0.folder == folder }.count
    }

    static func title(for filter: MeetingFilter) -> String {
        switch filter {
        case .all: String(localized: "All Meetings")
        case .starred: String(localized: "Starred")
        case .needsNotes: String(localized: "Needs Notes")
        case .folder(let name): name
        }
    }

    /// "Meetings › Product" for a meeting in a folder, else "Meetings".
    static func breadcrumb(for meeting: Meeting) -> String {
        let root = String(localized: "Meetings")
        return meeting.folder.map { "\(root) › \($0)" } ?? root
    }

    /// "2026-11-07 Friday release go-ahead.md", safe for any file system.
    static func exportFileName(for meeting: Meeting) -> String {
        let day = meeting.startedAt.formatted(.iso8601.year().month().day())
        let title = meeting.title
            .components(separatedBy: CharacterSet(charactersIn: "/\\:?%*|\"<>\n"))
            .joined(separator: "-")
            .trimmingCharacters(in: .whitespaces)
        return "\(day) \(title.isEmpty ? String(localized: "Meeting") : title).md"
    }
}

// MARK: - Actions

/// Meeting actions shared by the sidebar, the meetings list and the notes toolbar, plus the
/// prompt/undo state they need. Owned by AppModel; the sidebar presents its alerts and undo banner.
@MainActor
@Observable
final class MeetingActions {

    enum Prompt: Equatable {
        case renameMeeting(Meeting.ID)
        /// New folder, optionally moving a meeting into it.
        case newFolder(moving: Meeting.ID?)
        case renameFolder(String)
        case addParticipant(Meeting.ID)
        case renameParticipant(Meeting.ID, String)
        /// A new person for the transcript turn at `line`, or for every unknown line when nil.
        case nameSpeaker(Meeting.ID, line: Int?)
    }

    var prompt: Prompt?
    var promptText = ""
    /// A deleted meeting that can still be restored.
    private(set) var deleted: Meeting?

    @ObservationIgnored private var undoGeneration = 0
    @ObservationIgnored private let log = Logger(subsystem: "studio.noisyneighbor.earshot", category: "meetings")

    static let undoWindow: Duration = .seconds(6)

    func beginRename(_ meeting: Meeting) {
        promptText = meeting.title
        prompt = .renameMeeting(meeting.id)
    }

    func beginNewFolder(moving id: Meeting.ID? = nil) {
        promptText = ""
        prompt = .newFolder(moving: id)
    }

    func beginAddParticipant(to id: Meeting.ID) {
        promptText = ""
        prompt = .addParticipant(id)
    }

    func beginNameSpeaker(in id: Meeting.ID, line: Int?) {
        promptText = ""
        prompt = .nameSpeaker(id, line: line)
    }

    func beginRenameParticipant(_ name: String, in id: Meeting.ID) {
        promptText = name
        prompt = .renameParticipant(id, name)
    }

    func beginRenameFolder(_ name: String) {
        promptText = name
        prompt = .renameFolder(name)
    }

    func commitPrompt(model: AppModel) {
        defer { prompt = nil }
        let text = promptText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, let prompt else { return }
        switch prompt {
        case .renameMeeting(let id):
            model.meetings.rename(id, to: text)
        case .newFolder(let moving):
            model.meetings.createFolder(text)
            if let moving { model.meetings.move(moving, toFolder: text) }
        case .renameFolder(let old):
            model.meetings.renameFolder(old, to: text)
            if model.navigation.filter == .folder(old) { model.navigation.filter = .folder(text) }
        case .addParticipant(let id):
            model.meetings.addParticipant(text, to: id)
        case .renameParticipant(let id, let old):
            model.meetings.renameParticipant(old, to: text, in: id)
        case .nameSpeaker(let id, let line?):
            model.meetings.setSpeaker(text, forTurnAt: line, in: id)
        case .nameSpeaker(let id, nil):
            model.meetings.nameUnknownSpeakers(text, in: id)
        }
    }

    func deleteFolder(_ name: String, model: AppModel) {
        model.meetings.deleteFolder(name)
        if model.navigation.filter == .folder(name) { model.navigation.filter = .all }
    }

    func copyNotes(_ meeting: Meeting) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(meeting.markdown, forType: .string)
    }

    func exportMarkdown(_ meeting: Meeting) {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [UTType(filenameExtension: "md") ?? .plainText]
        panel.nameFieldStringValue = MeetingQuery.exportFileName(for: meeting)
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            try meeting.markdown.write(to: url, atomically: true, encoding: .utf8)
        } catch {
            log.error("export failed: \(error.localizedDescription)")
            NSAlert(error: error).runModal()
        }
    }

    func showInFinder(_ meeting: Meeting, store: MeetingStore) {
        NSWorkspace.shared.activateFileViewerSelecting([store.fileURL(for: meeting.id)])
    }

    func delete(_ id: Meeting.ID, model: AppModel) {
        guard let removed = model.meetings.delete(id) else { return }
        if model.navigation.meetingID == id { model.navigation.meetingID = nil }
        deleted = removed
        undoGeneration += 1
        let generation = undoGeneration
        Task { [weak self] in
            try? await Task.sleep(for: Self.undoWindow)
            guard let self, self.undoGeneration == generation else { return }
            self.deleted = nil
        }
    }

    func undoDelete(model: AppModel) {
        guard let meeting = deleted else { return }
        deleted = nil
        undoGeneration += 1
        model.meetings.restore(meeting)
        model.navigation.section = .meetings
        model.navigation.meetingID = meeting.id
    }

    /// Merges the transcripts into the earliest meeting, opens it and writes fresh notes.
    func combine(_ ids: [Meeting.ID], model: AppModel) {
        guard canCombine(ids, model: model), let kept = model.meetings.combine(ids) else { return }
        select(kept, navigation: model.navigation)
        model.recorder.resummarize(kept)
    }

    /// Not while anything is recording or being summarized: those meetings are still changing.
    func canCombine(_ ids: some Collection<Meeting.ID>, model: AppModel) -> Bool {
        ids.count > 1 && model.recorder.state == .idle
    }

    /// Meetings worth offering to combine with: the closest in time, with a transcript.
    static func combineCandidates(for meeting: Meeting, in meetings: [Meeting], busy: Meeting.ID?) -> [Meeting] {
        meetings
            .filter { $0.id != meeting.id && $0.id != busy && !$0.lines.isEmpty && $0.endedAt != nil }
            .sorted { abs($0.startedAt.timeIntervalSince(meeting.startedAt)) < abs($1.startedAt.timeIntervalSince(meeting.startedAt)) }
            .prefix(8)
            .map { $0 }
    }

    func select(_ id: Meeting.ID, navigation: AppNavigation) {
        navigation.section = .meetings
        navigation.meetingID = id
    }
}

/// The per-meeting actions, used as a context menu and in the notes toolbar's More menu.
struct MeetingActionsMenu: View {
    let meeting: Meeting
    let model: AppModel
    private var actions: MeetingActions { model.meetingActions }
    /// The meeting being recorded or summarized can't be edited away from under the recorder.
    private var isBusy: Bool { model.recorder.current?.id == meeting.id }

    private var selection: Set<Meeting.ID> { model.navigation.selectedMeetings }

    var body: some View {
        if selection.count > 1, selection.contains(meeting.id) {
            Button("Combine \(selection.count) Meetings") { actions.combine(Array(selection), model: model) }
                .disabled(!actions.canCombine(selection, model: model))
            Divider()
        }
        Button("Rename…") { actions.beginRename(meeting) }.disabled(isBusy)
        Button(meeting.isStarred ? "Unstar" : "Star") { model.meetings.toggleStar(meeting.id) }
            .keyboardShortcut("d", modifiers: .command)
            .disabled(isBusy)
        Divider()
        Button("Copy Notes") { actions.copyNotes(meeting) }
        Button("Export as Markdown…") { actions.exportMarkdown(meeting) }
        ShareLink(item: meeting.markdown, subject: Text(verbatim: meeting.title)) { Text("Share…") }
        Divider()
        Button("Regenerate Notes") { model.recorder.resummarize(meeting.id) }
            .disabled(model.recorder.state != .idle || meeting.lines.isEmpty)
        Menu("Combine With") {
            ForEach(MeetingActions.combineCandidates(
                for: meeting, in: model.meetings.meetings, busy: model.recorder.current?.id)) { other in
                Button("\(other.title) · \(other.startedAt.formatted(date: .abbreviated, time: .shortened))") {
                    actions.combine([meeting.id, other.id], model: model)
                }
            }
        }
        .disabled(isBusy || model.recorder.state != .idle || meeting.lines.isEmpty)
        Menu("Move to Folder") {
            ForEach(model.meetings.folders, id: \.self) { folder in
                Toggle(folder, isOn: Binding(
                    get: { meeting.folder == folder },
                    set: { _ in model.meetings.move(meeting.id, toFolder: folder) }))
            }
            Toggle("No Folder", isOn: Binding(
                get: { meeting.folder == nil },
                set: { _ in model.meetings.move(meeting.id, toFolder: nil) }))
            Divider()
            Button("New Folder…") { actions.beginNewFolder(moving: meeting.id) }
        }
        .disabled(isBusy)
        Button("Show in Finder") { actions.showInFinder(meeting, store: model.meetings) }
        Divider()
        Button("Delete", role: .destructive) { actions.delete(meeting.id, model: model) }
            .disabled(isBusy)
    }
}

// MARK: - Section

/// The Meetings section: the selected meeting's notes or live view, else the filtered list.
struct MeetingsSection: View {
    let model: AppModel

    var body: some View {
        if model.navigation.selectedMeetings.count > 1 {
            MeetingSelectionView(model: model)
        } else if let id = model.navigation.meetingID, let meeting = meeting(id) {
            if model.recorder.current?.id == id && model.recorder.state == .recording {
                LiveMeetingView(meeting: meeting, recorder: model.recorder)
            } else {
                MeetingNotesView(meeting: meeting, model: model)
            }
        } else {
            MeetingList(model: model)
        }
    }

    /// The live copy while recording or summarizing, else the saved one.
    private func meeting(_ id: Meeting.ID) -> Meeting? {
        model.recorder.current?.id == id ? model.recorder.current : model.meetings.meetings.first { $0.id == id }
    }
}

/// Several meetings picked in the sidebar: what's selected, and combining them.
private struct MeetingSelectionView: View {
    let model: AppModel

    private var selected: [Meeting] {
        model.meetings.meetings.filter { model.navigation.selectedMeetings.contains($0.id) }
            .sorted { $0.startedAt < $1.startedAt }
    }

    var body: some View {
        let selected = selected
        VStack(alignment: .leading, spacing: 16) {
            Text("\(selected.count) meetings selected").font(.system(size: 24, weight: .bold))
            VStack(alignment: .leading, spacing: 8) {
                ForEach(selected) { MeetingRow(meeting: $0, recorder: model.recorder) }
            }
            Button("Combine \(selected.count) Meetings") {
                model.meetingActions.combine(selected.map(\.id), model: model)
            }
            .buttonStyle(.borderedProminent)
            .disabled(!model.meetingActions.canCombine(selected.map(\.id), model: model))
            Text("Transcripts are joined in time order into the earliest meeting, the others are removed, and the notes are rewritten.")
                .font(.callout)
                .foregroundStyle(.secondary)
            Spacer()
        }
        .padding(28)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct MeetingList: View {
    let model: AppModel

    private var navigation: AppNavigation { model.navigation }
    private var meetings: [Meeting] {
        MeetingQuery.apply(model.meetings.meetings, filter: navigation.filter, query: navigation.query)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .firstTextBaseline) {
                Text(verbatim: MeetingQuery.title(for: navigation.filter)).font(.system(size: 24, weight: .bold))
                Text("\(meetings.count) meetings").font(.callout).foregroundStyle(.secondary)
                Spacer()
                if navigation.filter != .all || !navigation.query.isEmpty {
                    Button("Show All") {
                        navigation.filter = .all
                        navigation.query = ""
                    }
                }
            }
            .padding(.horizontal, 28)
            .padding(.top, 26)
            .padding(.bottom, 12)

            if meetings.isEmpty {
                Group {
                    if !navigation.query.isEmpty {
                        ContentUnavailableView.search(text: navigation.query)
                    } else if model.meetings.meetings.isEmpty {
                        ContentUnavailableView("No meetings yet", systemImage: "person.2.wave.2",
                                               description: Text("Earshot offers to take notes when it detects a call."))
                    } else {
                        ContentUnavailableView("Nothing here", systemImage: "tray",
                                               description: Text("No meetings match this filter."))
                    }
                }
                .frame(maxHeight: .infinity)
            } else {
                List(meetings) { meeting in
                    Button {
                        model.meetingActions.select(meeting.id, navigation: navigation)
                    } label: {
                        HStack(alignment: .top, spacing: 10) {
                            Image(systemName: meeting.isStarred ? "star.fill" : "star")
                                .foregroundStyle(meeting.isStarred ? Color.yellow : Color.secondary.opacity(0.4))
                                .font(.caption)
                                .padding(.top, 4)
                                .accessibilityHidden(!meeting.isStarred)
                            MeetingRow(meeting: meeting, recorder: model.recorder)
                            Spacer()
                            if let folder = meeting.folder { Chip(text: folder, color: .secondary) }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .contextMenu { MeetingActionsMenu(meeting: meeting, model: model) }
                }
                .listStyle(.inset)
            }
        }
    }
}
