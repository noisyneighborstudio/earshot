import Foundation
import Testing
@testable import Earshot

struct HomeLogicTests {
    private func date(hour: Int) -> Date {
        Calendar.current.date(bySettingHour: hour, minute: 0, second: 0, of: Date(timeIntervalSince1970: 1_800_000_000))!
    }

    @Test func greetingByTimeOfDay() {
        #expect(HomeLogic.greeting(for: date(hour: 8)) == "Good morning")
        #expect(HomeLogic.greeting(for: date(hour: 14)) == "Good afternoon")
        #expect(HomeLogic.greeting(for: date(hour: 21)) == "Good evening")
        #expect(HomeLogic.greeting(for: date(hour: 2)) == "Good evening")
    }

    @Test func summaryFirstSentence() {
        let notes = "# Release\n## Summary\nThe team agreed to ship Friday. QA is green.\n## Decisions\n- Ship"
        #expect(HomeLogic.summaryLine(from: notes) == "The team agreed to ship Friday.")
        #expect(HomeLogic.summaryLine(from: "# Title\nJust one line without a period") == "Just one line without a period")
        #expect(HomeLogic.summaryLine(from: "Version 2.4 ships now! Great.") == "Version 2.4 ships now!")
        #expect(HomeLogic.summaryLine(from: nil) == nil)
        #expect(HomeLogic.summaryLine(from: "# Only a title") == nil)
    }

    @Test func openItemsMineFirstThenNewest() {
        var older = Meeting(title: "Older", platform: "", startedAt: Date(timeIntervalSince1970: 0))
        older.summary = "## Action items\n- [ ] Priya: Old task\n- [ ] Me: My old task"
        var newer = Meeting(title: "Newer", platform: "", startedAt: Date(timeIntervalSince1970: 1000))
        newer.summary = "## Action items\n- [ ] Jonas: New task\n- [x] Me: Done task\n- [ ] Unassigned: Loose end"
        let items = HomeLogic.openActionItems([older, newer], limit: 10)
        #expect(items.map(\.text) == ["My old task", "New task", "Loose end", "Old task"])
        #expect(HomeLogic.openActionItems([older, newer], limit: 2).count == 2)
    }

    @Test func firstRunOnlyWhenEmpty() {
        #expect(HomeLogic.isFirstRun(history: [], meetings: []))
        #expect(!HomeLogic.isFirstRun(history: [HistoryEntry(app: "", raw: "hi")], meetings: []))
    }
}

struct NotesOutlineTests {
    @Test func sectionsKindsAndNesting() {
        let notes = """
        ## Summary
        We met.
        ## Key points
        - **Repo:**
          - Moved over.
        - Plain
        ## Action items
        - [ ] Me: Ship it
        - [x] Done thing
        ## Besprechung
        """
        let sections = NotesOutline.sections(in: notes)
        #expect(sections.map(\.kind) == [.summary, .keyPoints, .actions])
        #expect(sections[1].entries.map(\.item) == [
            .topic("Repo", level: 0), .bullet("Moved over.", level: 1), .bullet("Plain", level: 0),
        ])
        #expect(sections[2].entries.map(\.line) == [7, 8])
        #expect(sections[2].entries[0].item == .task(owner: "Me", text: "Ship it", done: false))
        #expect(sections[2].tasks.done == 1 && sections[2].tasks.total == 2)
    }

    @Test func untitledTasksBecomeActions() {
        let sections = NotesOutline.sections(in: "Intro\n- [ ] Call Bob")
        #expect(sections.count == 1)
        #expect(sections[0].title == nil)
        #expect(sections[0].kind == .actions)
    }
}

struct SpeakerNamingTests {
    private func meeting() -> Meeting {
        var meeting = Meeting(title: "Sync", platform: "Zoom", startedAt: .now)
        meeting.lines = [
            .init(speaker: .others, start: 0, text: "a"),
            .init(speaker: .others, start: 1, text: "b"),
            .init(speaker: .me, start: 2, text: "c"),
            .init(speaker: .others, start: 3, text: "d"),
            .init(speaker: .others, start: 4, text: "e", name: "Basia"),
        ]
        return meeting
    }

    @Test func namesOneTurn() {
        var meeting = meeting()
        #expect(meeting.turn(at: 1) == 0..<2)
        meeting.setSpeaker("Johnny", forTurnAt: 1)
        #expect(meeting.lines.map(\.name) == ["Johnny", "Johnny", nil, nil, "Basia"])
        #expect(meeting.participants == ["Johnny"])
    }

    @Test func namesAllUnknown() {
        var meeting = meeting()
        meeting.nameUnknownSpeakers("Johnny")
        #expect(meeting.lines.map(\.name) == ["Johnny", "Johnny", nil, "Johnny", "Basia"])
    }

    @Test func actionItemOwnersBecomeParticipants() {
        var meeting = meeting()
        meeting.participants = ["Basia"]
        meeting.summary = "## Action items\n- [ ] Me: a\n- [ ] Matt: b\n- [x] Basia: c\n- [ ] Unassigned: d\n- [ ] Matt: e"
        meeting.adoptActionItemOwners()
        #expect(meeting.participants == ["Basia", "Matt"])
    }

    @Test func ignoresMeAndBlank() {
        var meeting = meeting()
        meeting.setSpeaker("Me", forTurnAt: 0)
        meeting.setSpeaker("  ", forTurnAt: 0)
        #expect(meeting.lines[0].name == nil)
        #expect(meeting.turn(at: 2) == 2..<2)
    }
}

struct CallCaptionsTests {
    private func text(_ s: String) -> AXNode { AXNode(role: "AXStaticText", text: s) }
    private func block(_ name: String, _ words: String) -> AXNode {
        AXNode(role: "AXGroup", children: [
            AXNode(role: "AXGroup", children: [AXNode(role: "AXImage"), text(name)]),
            AXNode(role: "AXGroup", children: [text(words)]),
        ])
    }

    @Test func readsBlocksThroughWrappers() {
        let region = AXNode(role: "AXGroup", children: [AXNode(role: "AXGroup", children: [
            block("Matt Smith", "hello there"), block("You", "hi Matt"), AXNode(role: "AXGroup"), AXNode(role: "AXButton"),
        ])])
        #expect(CallCaptions.blocks(in: region) == [
            CaptionBlock(name: "Matt Smith", text: "hello there"), CaptionBlock(name: "You", text: "hi Matt"),
        ])
    }

    /// Safari's shape, from a real Meet call: name and words are sibling groups.
    @Test func readsFlatSiblingsInPairs() {
        let group = { (s: String) in AXNode(role: "AXGroup", children: [self.text(s)]) }
        let region = AXNode(role: "AXGroup", children: [
            group("Haider Albassam"), group("nice to chat with you"), group("You"), group("fake it till you make it"), group("Haider Albassam"),
        ])
        #expect(CallCaptions.blocks(in: region) == [
            CaptionBlock(name: "Haider Albassam", text: "nice to chat with you"), CaptionBlock(name: "You", text: "fake it till you make it"),
        ])
    }

    @Test func rejectsRegionsThatArentCaptions() {
        #expect(CallCaptions.blocks(in: AXNode(role: "AXGroup", children: [text("Meeting details")])) == nil)
        let sentence = AXNode(role: "AXGroup", children: [AXNode(role: "AXGroup", children: [
            text("This is a long sentence and not a name"), text("more"),
        ])])
        #expect(CallCaptions.blocks(in: sentence) == nil)
    }

    @Test func talkingIsWhoeverHasTheNewestCaption() {
        var tracker = CaptionTracker()
        let matt = CaptionBlock(name: "Matt", text: "hello")
        #expect(tracker.talking([matt]) == ["Matt"])
        #expect(tracker.talking([matt]) == [])
        #expect(tracker.talking([matt, CaptionBlock(name: "You", text: "hi")]) == [])
        let basia = CaptionBlock(name: "Basia", text: "so")
        #expect(tracker.talking([matt, CaptionBlock(name: "You", text: "hi"), basia]) == ["Basia"])
        // An edit to an older block isn't someone talking.
        #expect(tracker.talking([CaptionBlock(name: "Matt", text: "hello!"), CaptionBlock(name: "You", text: "hi"), basia]) == [])
    }
}

struct CaptionsToggleTests {
    @Test func recognizesTheCaptionsButton() {
        #expect(CallCaptions.isCaptionsToggle(AXNode(role: "AXCheckBox"), description: "Turn on captions"))
        let icon = AXNode(role: "AXCheckBox", children: [AXNode(role: "AXStaticText", text: "closed_caption_off")])
        #expect(CallCaptions.isCaptionsToggle(icon, description: "Untertitel aktivieren"))
        #expect(!CallCaptions.isCaptionsToggle(AXNode(role: "AXCheckBox"), description: "Turn off microphone"))
    }
}

struct VocabularyTests {
    private let vocabulary = Vocabulary("React\nBasha -> Basia\nlift → Lyft\n -> Nothing\nBasia")

    @Test func parsesTermsAndCorrections() {
        #expect(vocabulary.terms == ["React", "Basia", "Lyft"])
        #expect(vocabulary.corrections == [.init(heard: "Basha", meant: "Basia"), .init(heard: "lift", meant: "Lyft")])
    }

    @Test func correctsWholeWordsIgnoringCase() {
        #expect(vocabulary.apply("Talk to basha about Basha's plan") == "Talk to Basia about Basia's plan")
        #expect(vocabulary.apply("Bashamel and uplift stay") == "Bashamel and uplift stay")
    }

    @Test func tellsClaude() {
        #expect(vocabulary.promptLine == "Vocabulary: React, Basia, Lyft (often misheard: \"Basha\" → Basia, \"lift\" → Lyft)")
        #expect(Vocabulary("").promptLine == nil)
        let meeting = Meeting(title: "Sync", platform: "", startedAt: .now)
        #expect(MeetingSummarizer.input(for: meeting, vocabulary: vocabulary).contains("Vocabulary: React"))
    }
}
