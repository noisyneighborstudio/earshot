//! SFSpeechRecognizer cancels the previous task in the same process. The
//! microphone stays in the app. Only the app opens the system audio tap.
//! The bundled helper receives mono PCM over stdin and returns JSON over stdout.
use crate::macos_call_audio::CallAudio;
use crate::macos_speech::SpeechCallbacks;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize)]
pub(crate) enum Reply {
    Partial(String),
    Words(Vec<crate::model::TranscriptSegment>),
    Done,
    Final(String, Option<String>),
}

pub(crate) struct CallWorker {
    child: Child,
    stopped: Arc<AtomicBool>,
    audio: Option<CallAudio>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Drop for CallWorker {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // Close the read side first, unblocking even a stalled PCM writer.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl CallWorker {
    // Dropping the tap drains its queue and closes the PCM pipe. The helper
    // then sends the final segments followed by Done before exiting.
    pub fn finish(mut self) {
        let audio = self.audio.take();
        let drain = std::thread::spawn(move || drop(audio));
        let deadline = Instant::now() + Duration::from_secs(4);
        while self.reader.as_ref().is_some_and(|r| !r.is_finished()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.stopped.store(true, Ordering::Release);
        let _ = self.child.kill();
        let _ = drain.join();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }

    pub fn start(
        helper: &Path,
        ids: &[u32],
        locale: &str,
        vocab: &[String],
        callbacks: SpeechCallbacks,
    ) -> Result<Self, String> {
        let child = Command::new(helper)
            .arg("--call-speech")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not start call transcription ({e})."))?;
        let stopped = Arc::new(AtomicBool::new(false));
        let mut worker = Self {
            child,
            stopped: stopped.clone(),
            audio: None,
            reader: None,
        };
        let mut input = worker.child.stdin.take().unwrap();
        let output = worker.child.stdout.take().unwrap();
        let config = serde_json::to_string(&(locale, vocab)).map_err(|e| e.to_string())?;
        writeln!(input, "{config}").map_err(|e| e.to_string())?;
        let notify = callbacks.on_final.clone();
        let mut first = None;
        let mut heard = false;
        let mut warned = false;
        worker.audio = Some(CallAudio::start(ids, move |rate, samples| {
            if stopped.load(Ordering::Acquire) {
                return;
            }
            // The tap supplies at most 1024 native-endian Float32 samples.
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    samples.as_ptr().cast::<u8>(),
                    std::mem::size_of_val(samples),
                )
            };
            if input
                .write_all(&rate.to_ne_bytes())
                .and_then(|_| input.write_all(&(samples.len() as u32).to_ne_bytes()))
                .and_then(|_| input.write_all(bytes))
                .is_err()
            {
                return;
            }
            if !heard {
                let started = first.get_or_insert_with(Instant::now);
                heard = samples.iter().any(|v| *v != 0.0);
                if heard && warned {
                    notify(String::new(), Some(String::new()));
                } else if !heard && !warned && started.elapsed() >= Duration::from_secs(15) {
                    warned = true;
                    notify(
                        String::new(),
                        Some(
                            "No call audio detected yet. Check System Audio Recording permission."
                                .into(),
                        ),
                    );
                }
            }
        })?);
        let stopped = worker.stopped.clone();
        worker.reader = Some(
            std::thread::Builder::new()
                .name("earshot.call-results".into())
                .spawn(move || {
                    for line in BufReader::new(output).lines().map_while(Result::ok) {
                        if stopped.load(Ordering::Acquire) {
                            return;
                        }
                        match serde_json::from_str(&line) {
                            Ok(Reply::Done) => return,
                            Ok(Reply::Words(words)) => (callbacks.on_words)(words),
                            Ok(Reply::Partial(text)) => (callbacks.on_partial)(text),
                            Ok(Reply::Final(text, error)) => (callbacks.on_final)(text, error),
                            Err(_) => break,
                        }
                    }
                    if !stopped.swap(true, Ordering::AcqRel) {
                        (callbacks.on_final)(
                            String::new(),
                            Some(
                                "Call transcription stopped unexpectedly. Restart the recording."
                                    .into(),
                            ),
                        );
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(worker)
    }
}

pub(crate) fn write_reply(reply: Reply) {
    let mut out = std::io::stdout().lock();
    let _ = serde_json::to_writer(&mut out, &reply);
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

pub(crate) fn read_pcm(
    mut input: impl Read,
    mut consume: impl FnMut(f64, &[f32]),
) -> std::io::Result<()> {
    let mut bytes = [0u8; 4096];
    let mut samples = [0.0f32; 1024];
    loop {
        let mut rate = [0; 8];
        let mut len = [0; 4];
        if let Err(e) = input.read_exact(&mut rate) {
            return if e.kind() == std::io::ErrorKind::UnexpectedEof {
                Ok(())
            } else {
                Err(e)
            };
        }
        input.read_exact(&mut len)?;
        let rate = f64::from_ne_bytes(rate);
        let n = u32::from_ne_bytes(len) as usize;
        if !(1..=samples.len()).contains(&n) || !(8000.0..=384000.0).contains(&rate) {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        input.read_exact(&mut bytes[..n * 4])?;
        for (dst, src) in samples[..n].iter_mut().zip(bytes.as_chunks::<4>().0) {
            *dst = f32::from_ne_bytes(*src);
        }
        consume(rate, &samples[..n]);
    }
}
