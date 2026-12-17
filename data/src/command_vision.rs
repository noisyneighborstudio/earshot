//! One observation per explicit request. Neither path accepts a step, key,
//! pointer position, or executable proposal from the model.
use super::{
    assistant::{self, Attachment, Response},
    *,
};

extern "C" {
    fn earshot_live(id: u64, source: *mut c_void, png: *const c_char) -> i32;
    fn earshot_read_text(png: *const c_char, session: u64) -> *mut c_char;
    fn earshot_frame(
        source: *mut c_void,
        session: u64,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) -> *mut c_char;
    pub(super) fn earshot_hide_preview(session: u64);
    pub(super) fn earshot_outline(
        target: *mut c_void,
        items: *mut c_void,
        index: u32,
        session: u64,
    ) -> bool;
}

enum Source {
    Window([u32; 4]),
    Labels,
}

fn parse(raw: &str) -> Result<(String, Source), String> {
    if let Some(args) = raw.strip_prefix("/locate ") {
        return Ok((format!("/ask {args}"), Source::Labels));
    }
    let error =
        "Use /explain PROVIDER MODEL window QUESTION or replace window with x,y,width,height.";
    let mut args = raw.strip_prefix("/explain ").ok_or(error)?.splitn(4, ' ');
    let provider = args.next().ok_or(error)?;
    let model = args.next().ok_or(error)?;
    let input = args.next().ok_or(error)?;
    let question = args.next().ok_or(error)?;
    let rect = if input == "window" {
        [0; 4]
    } else {
        let rect: [u32; 4] = input
            .split(',')
            .map(str::parse)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| error)?
            .try_into()
            .map_err(|_| error)?;
        if rect[2] == 0 || rect[3] == 0 || rect.iter().any(|&v| v > 32768) {
            return Err(error.into());
        }
        rect
    };
    Ok((
        format!("/ask {provider} {model} {question}"),
        Source::Window(rect),
    ))
}

pub(super) struct Preview(u64);
impl Drop for Preview {
    fn drop(&mut self) {
        unsafe { earshot_hide_preview(self.0) }
    }
}

pub(super) fn local_frame(
    s: &Session,
    source: &CaptureSource,
    rect: [u32; 4],
) -> Result<(Preview, CString), String> {
    let [x, y, w, h] = rect;
    let preview = Preview(s.id);
    let ptr = unsafe { earshot_frame(source.0, s.id, x, y, w, h) };
    if ptr.is_null() {
        return Err("Could not preview that window or crop. Nothing shared.".into());
    }
    let png = unsafe { CStr::from_ptr(ptr) }.to_owned();
    unsafe { libc::free(ptr.cast()) };
    Ok((preview, png))
}

pub(super) fn read_local(s: &Session, target: Arc<Target>) -> Result<String, String> {
    if !unsafe { earshot_group(1) && earshot_screen_access() } {
        return Err("Enable Local capture and grant screen access first.".into());
    }
    let source = CaptureSource::bind(&target, s, false)?;
    let app = Mac::bound(target, "Read locally")?;
    approve_once(
        s,
        &format!(
            "Read text from the {} window on this Mac? No provider, file or clipboard.",
            app.app
        ),
        || source.check(),
    )?;
    owned(s.id, |st| panel(st, 3, "Reading text on this Mac…"));
    let (_preview, png) = local_frame(s, &source, [0; 4])?;
    let ptr = unsafe { earshot_read_text(png.as_ptr(), s.id) };
    if ptr.is_null() {
        return Err("No text detected or recognition stopped.".into());
    }
    let text = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    unsafe { libc::free(ptr.cast()) };
    app.check()?;
    if !s.active() {
        return Err("Stopped.".into());
    }
    Ok(format!("Recognized text · Local only\n{text}"))
}

pub(super) fn live(
    s: &Session,
    target: Option<Arc<Target>>,
    share: bool,
) -> Result<String, String> {
    let id = s.id;
    let capture = if share {
        if !unsafe { earshot_group(7) && earshot_group(1) && earshot_screen_access() } {
            return Err("Enable Screen assistance and Local capture for window sharing.".into());
        }
        Some(CaptureSource::bind(
            target.as_ref().ok_or("Missing window.")?,
            s,
            false,
        )?)
    } else {
        None
    };
    let check = || -> Result<(), String> {
        if !s.active() || offline() || !unsafe { earshot_group(9) } {
            return Err("Live stopped.".into());
        }
        if let Some(source) = &capture {
            if !unsafe { earshot_group(7) && earshot_group(1) && earshot_screen_access() } {
                return Err("Window sharing is unavailable.".into());
            }
            source.check()?;
        }
        Ok(())
    };
    check()?;
    let mut frame = None;
    if let Some(source) = &capture {
        let t = target.as_ref().ok_or("Missing window.")?;
        let app = Mac::bound(t.clone(), "")?.app;
        approve_once(
            s,
            &format!(
                "Preview the {app} window locally for Live? Sharing requires another approval."
            ),
            check,
        )?;
        owned(id, |st| panel(st, 3, "Preparing Live preview…"));
        frame = Some(local_frame(s, source, [0; 4])?);
        let message=format!("Share this {app} window with OpenAI at api.openai.com every five seconds for up to 45 seconds? Future changes will also be visible. Stop sharing at any time.");
        approve_once(s, &message, check)?;
    }
    let source = if share {
        "and the approved window"
    } else {
        "only, without screen sharing"
    };
    let message=format!("Start OpenAI Realtime at api.openai.com? Send your microphone {source} for up to 45 seconds. Charges may apply. Text replies only. Esc stops.");
    approve_once(s, &message, check)?;
    check()?;
    owned(id, |st| panel(st, 3, "Connecting to OpenAI Realtime…"));
    LIVE_STREAMING.store(true, SeqCst);
    let elapsed = unsafe {
        earshot_live(
            id,
            capture.as_ref().map_or(std::ptr::null_mut(), |t| t.0),
            frame
                .as_ref()
                .map_or(std::ptr::null(), |(_, png)| png.as_ptr()),
        )
    };
    LIVE_STREAMING.store(false, SeqCst);
    match elapsed {
        -2 => Err("Configure the OpenAI API key in Assistant setup.".into()),
        -3 => Err("Microphone unavailable. Check access and start a new session.".into()),
        ..0 => Err("Live ended. Check the connection and start a fresh session.".into()),
        _ => Ok(format!(
            "OpenAI Live ended after {elapsed} s. Microphone and sharing stopped."
        )),
    }
}

pub(super) fn observe(
    chat: &mut assistant::Conversation,
    raw: &str,
    s: &Session,
    target: &Arc<Target>,
    verified: Option<&(String, String)>,
) -> Result<String, String> {
    if !unsafe { earshot_group(7) } {
        return Err("Enable Screen assistance separately in the bar’s Settings menu.".into());
    }
    let (request, source) = parse(raw)?;
    let question = chat.start(&request)?;
    let app = Mac::bound(target.clone(), "")?.app;
    let check = || -> Result<(), String> {
        if target.valid() && s.active() {
            Ok(())
        } else {
            Err("Target changed or stopped.".into())
        }
    };
    let id = s.id;
    let review = chat.review(&question);
    let mut found = None;
    let result = match source {
        Source::Window([x, y, w, h]) => {
            if !unsafe { earshot_group(1) && earshot_screen_access() } {
                return Err("Enable Local capture and grant screen access first.".into());
            }
            if !chat.verified_image(verified) {
                return Err("First run /test PROVIDER MODEL image for this model.".into());
            }
            let source = CaptureSource::bind(target, s, false)?;
            let check = || {
                check()?;
                source.check()
            };
            let region = if w == 0 {
                "window".to_owned()
            } else {
                format!("crop {x},{y},{w},{h}")
            };
            let message = format!(
                "Create a local preview of the {app} {region}? Sharing requires another approval."
            );
            approve_once(s, &message, check)?;
            owned(id, |st| panel(st, 3, "Preparing a local preview…"));
            let (preview, png) = local_frame(s, &source, [x, y, w, h])?;
            approve_once(
                s,
                &format!("Send this preview of the {app} {region} with your question?\n{review}"),
                check,
            )?;
            check()?;
            drop(preview);
            owned(id, |st| panel(st, 3, "Waiting for an explanation…"));
            chat.ask(
                s,
                question,
                Attachment::Frame(png.to_str().map_err(|_| "Invalid image.")?),
            )?
        }
        Source::Labels => {
            if !unsafe { earshot_group(0) } {
                return Err("Enable Control targeting first.".into());
            }
            let controls = Choices::scan(target, s, "")?;
            let mut labels = Vec::new();
            for i in 0..48 {
                let ptr = unsafe { earshot_label(controls.items, i) };
                if ptr.is_null() {
                    break;
                }
                let label = unsafe { CStr::from_ptr(ptr) }
                    .to_string_lossy()
                    .into_owned();
                unsafe { libc::free(ptr.cast()) };
                if !assistant::line(&label, 512) {
                    return Err("A control label could not be reviewed.".into());
                }
                labels.push(label);
            }
            if labels.is_empty() {
                return Err("No visible controls.".into());
            }
            let list = labels
                .iter()
                .enumerate()
                .map(|(i, l)| format!("{}. {l:?}", i + 1))
                .collect::<Vec<_>>()
                .join("\n");
            let message=format!("Share these {app} control labels for pointing only? No screenshot.\n{review}\n{list}");
            approve_once(s, &message, || controls.check())?;
            controls.check()?;
            found = Some(controls);
            owned(id, |st| panel(st, 3, "Looking for a matching label…"));
            chat.ask(s, question, Attachment::Labels(&labels))?
        }
    };
    check()?;
    match result {
        Response::Text(answer) => Ok(format!("Model reply · {answer}")),
        Response::Point(index) => {
            let controls = found.ok_or("Unexpected point.")?;
            controls.check()?;
            if !unsafe { earshot_outline(target.0, controls.items, index as u32, id) } {
                return Err("Control changed. Try again.".into());
            }
            thread::spawn(move || {
                while controls.check().is_ok() {
                    thread::sleep(Duration::from_millis(150));
                }
                unsafe { earshot_hide_marks(id) }
            });
            Ok("Outlined the suggested control. No input sent.".into())
        }
        Response::Proposal(_) | Response::Sequence(_) => {
            Err("Screen requests are read-only.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crop_requires_four_bounded_values_and_a_question() {
        assert!(matches!(
            parse("/explain ollama test 0,1,200,300 help"),
            Ok((_, Source::Window([0, 1, 200, 300])))
        ));
        for rect in [
            "0,0,0,1",
            "1,1,0",
            "1,2,3,4,5",
            "1,1,4294967295,1",
            "display",
            "",
        ] {
            assert!(parse(&format!("/explain ollama test {rect} help")).is_err());
        }
        assert!(matches!(
            parse("/locate ollama test click Send"),
            Ok((_, Source::Labels))
        ));
    }
}
