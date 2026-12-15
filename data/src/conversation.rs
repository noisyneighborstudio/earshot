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
            let mut previous: Option<&TranscriptSegment> = None;
            for (i, word) in words.iter().enumerate() {
                if speaker == Speaker::Me && echo[i] {
                    continue;
                }
                let new_turn = previous.is_none_or(|prev| {
                    // Speech may include trailing silence in the final word's
                    // duration, even across another speaker's entire reply.
                    let speech_end = prev.end.min(prev.start + 0.8);
                    let gap = word.start - speech_end;
                    if gap >= 0.85 {
                        return true;
                    }
                    if gap <= 0.0 {
                        return false;
                    }
                    let mut j = other.partition_point(|w| w.start <= speech_end);
                    while j < other.len() && other[j].start < word.start {
                        if speaker == Speaker::Me || !echo[j] {
                            return true;
                        }
                        j += 1;
                    }
                    false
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
