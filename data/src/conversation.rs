//! Each recognizer revises only its own current task. Keep the two timelines
//! independent until rendering so arrival order never determines turn order.
use crate::model::{Line, Speaker, TranscriptSegment, Vocabulary};

#[derive(Default, Clone, Debug)]
pub(crate) struct Conversation {
    mic: Track,
    call: Track,
    last_update: f64,
}

#[derive(Default, Clone, Debug)]
struct Track {
    words: Vec<TranscriptSegment>,
    committed: usize,
}

fn key(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase()
}

// A pause within a reply can be longer than the gap between two
// independent interjections in a fast exchange.
const TURN_PAUSE: f64 = 1.25;
const WORD_GAP: f64 = 0.30;

fn speech_end(word: &TranscriptSegment) -> f64 {
    // Speech can include trailing silence in the final word's duration,
    // even across another speaker's entire reply.
    word.end.min(word.start + 0.8)
}

// An interjection can split another speaker's turn. Individual words
// within an overlapping utterance should not each cause a handoff.
fn speech_runs<'a>(words: impl Iterator<Item = &'a TranscriptSegment>) -> Vec<(f64, f64)> {
    let mut runs: Vec<(f64, f64)> = Vec::new();
    for word in words {
        let end = speech_end(word);
        if let Some((_, last)) = runs.last_mut() {
            // Zero-duration words in a live draft only have arrival times.
            // Keep separate updates distinct until we have audio timings.
            if word.start == *last || (word.end > word.start && word.start - *last < WORD_GAP) {
                *last = last.max(end);
                continue;
            }
        }
        runs.push((word.start, end));
    }
    runs
}

impl Conversation {
    fn track(&mut self, speaker: Speaker) -> &mut Track {
        match speaker {
            Speaker::Me => &mut self.mic,
            Speaker::Others => &mut self.call,
        }
    }

    // Tentative SFTranscriptionSegments can have zero timestamps. Preserve when
    // each word first appeared until the recognizer supplies real timings.
    pub fn revise(&mut self, speaker: Speaker, text: &str, elapsed: f64, is_final: bool) {
        let at = elapsed.max(self.last_update + 0.000001);
        self.last_update = at;
        let track = self.track(speaker);
        let old = track.words.split_off(track.committed);
        let at = if is_final {
            old.last().map_or(at, |last| last.start)
        } else {
            at
        };
        let mut prefix = true;
        for (i, word) in text.split_whitespace().enumerate() {
            prefix &= old.get(i).is_some_and(|w| key(&w.text) == key(word));
            let time = if prefix { old[i].start } else { at };
            track.words.push(TranscriptSegment::new(time, time, word));
        }
        if is_final {
            track.committed = track.words.len();
        }
    }

    pub fn finalize(&mut self, speaker: Speaker, words: Vec<TranscriptSegment>) {
        let track = self.track(speaker);
        if let Some(first) = words.first() {
            // The last timestamped partial is often sent again as the final
            // result. Replace only its time range, keeping earlier turns.
            track.words.truncate(track.committed);
            let first_changed = track
                .words
                .partition_point(|w| w.start < first.start - 0.05);
            track.words.truncate(first_changed);
            track.words.extend(words);
        }
        track.committed = track.words.len();
    }

    pub fn lines(&self, vocabulary: &Vocabulary, name: Option<&str>) -> Vec<Line> {
        let mic = &self.mic.words;
        let call = &self.call.words;
        // Only suppress matching phrases heard at the same time. Someone
        // repeating a question later is a separate turn.
        let mut echo = vec![false; mic.len()];
        let mut first = 0;
        for (i, phrase) in mic.windows(4).enumerate() {
            while first < call.len() && call[first].start < phrase[0].start - 0.65 {
                first += 1;
            }
            if call[first..]
                .windows(4)
                .take_while(|other| other[0].start <= phrase[0].start + 0.65)
                .any(|other| {
                    phrase.iter().zip(other).all(|(a, b)| {
                        (a.start - b.start).abs() <= 0.65 && key(&a.text) == key(&b.text)
                    })
                })
            {
                echo[i..i + 4].fill(true);
            }
        }
        let mut lines = Vec::new();
        for (speaker, words, other) in [(Speaker::Others, call, mic), (Speaker::Me, mic, call)] {
            let runs = speech_runs(
                other
                    .iter()
                    .enumerate()
                    .filter_map(|(i, word)| (speaker == Speaker::Me || !echo[i]).then_some(word)),
            );
            let mut previous: Option<&TranscriptSegment> = None;
            for (i, word) in words.iter().enumerate() {
                if speaker == Speaker::Me && echo[i] {
                    continue;
                }
                let new_turn = previous.is_none_or(|prev| {
                    let end = speech_end(prev);
                    if word.start - end >= TURN_PAUSE {
                        return true;
                    }
                    let next = runs.partition_point(|&(start, _)| start <= end);
                    runs.get(next)
                        .is_some_and(|&(start, finish)| start < word.start && finish <= word.start)
                });
                if new_turn {
                    let label = if speaker == Speaker::Others {
                        name.map(str::to_owned)
                    } else {
                        None
                    };
                    lines.push(Line::new(speaker, word.start, word.text.clone(), label));
                } else if let Some(line) = lines.last_mut() {
                    line.text.push(' ');
                    line.text.push_str(&word.text);
                }
                previous = Some(word);
            }
        }
        for line in &mut lines {
            line.text = vocabulary.apply(&line.text);
        }
        lines.sort_by(|a, b| a.start.total_cmp(&b.start));
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(start: f64, end: f64, text: &str) -> TranscriptSegment {
        TranscriptSegment::new(start, end, text)
    }

    #[test]
    fn simultaneous_speech_keeps_both_utterances_intact() {
        // Reproduce a count over a list of stops. The other side keeps
        // speaking through the short gaps between numbers and vice versa.
        let call = vec![
            word(30.18, 30.75, "I list"),
            word(30.78, 31.17, "our"),
            word(31.2, 31.98, "stops."),
            word(32.02, 32.38, "Maple"),
            word(32.48, 32.84, "Street,"),
            word(32.94, 33.24, "Cedar"),
            word(33.30, 33.65, "Park,"),
            word(33.74, 34.15, "Ocean"),
            word(34.26, 34.56, "Avenue"),
            word(34.70, 35.72, "and the ferry terminal."),
        ];
        let mic = vec![
            word(32.09, 32.32, "1"),
            word(32.75, 33.01, "2"),
            word(33.29, 33.57, "3"),
            word(34.55, 34.69, "4"),
            word(35.09, 35.39, "5"),
        ];
        for (first, second) in [
            (Speaker::Others, Speaker::Me),
            (Speaker::Me, Speaker::Others),
        ] {
            let mut c = Conversation::default();
            c.finalize(second, mic.clone());
            c.finalize(first, call.clone());
            let lines = c.lines(&Vocabulary::default(), None);
            assert_eq!(lines.len(), 2, "{lines:?}");
            assert_eq!(lines[0].speaker, first);
            assert_eq!(lines[1].speaker, second);
            assert_eq!(lines[1].start, 32.09);
            assert_eq!(lines[1].text, "1 2 3 4 5");
        }
    }

    #[test]
    fn rapid_back_and_forth_keeps_every_reply() {
        let mut c = Conversation::default();
        c.finalize(
            Speaker::Me,
            vec![
                word(0.1, 0.35, "Ready?"),
                word(0.9, 1.15, "Set?"),
                word(1.7, 1.95, "Go!"),
            ],
        );
        c.finalize(
            Speaker::Others,
            vec![word(0.5, 0.75, "Yes."), word(1.3, 1.55, "Yep.")],
        );
        let lines = c.lines(&Vocabulary::default(), None);
        assert_eq!(
            lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["Ready?", "Yes.", "Set?", "Yep.", "Go!"]
        );
    }

    #[test]
    fn short_interjection_and_long_silence_still_break_turns() {
        let mut c = Conversation::default();
        c.finalize(
            Speaker::Others,
            vec![
                word(1.0, 1.35, "Ready?"),
                word(2.0, 2.45, "Great."),
                word(5.0, 5.6, "Next question."),
            ],
        );
        c.finalize(Speaker::Me, vec![word(1.5, 1.8, "Yes.")]);
        let lines = c.lines(&Vocabulary::default(), None);
        assert_eq!(
            lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["Ready?", "Yes.", "Great.", "Next question."]
        );
    }
}
