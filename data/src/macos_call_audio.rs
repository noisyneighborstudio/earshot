//! Read a process tap directly. AVAudioEngine's input node can retain the
//! default mic's format even after its audio unit switches to the aggregate.
use crate::macos_ffi::SystemAudioTapHandle;
use std::ffi::c_void;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::thread::JoinHandle;

#[repr(C)]
struct Buffer {
    channels: u32,
    bytes: u32,
    data: *const f32,
}

#[repr(C)]
struct BufferList {
    count: u32,
    first: Buffer,
}

type IoProc = unsafe extern "C" fn(
    u32,
    *const c_void,
    *const BufferList,
    *const c_void,
    *mut BufferList,
    *const c_void,
    *mut c_void,
) -> i32;

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioDeviceCreateIOProcID(
        device: u32,
        proc: IoProc,
        data: *mut c_void,
        id: *mut usize,
    ) -> i32;
    fn AudioDeviceStart(device: u32, id: usize) -> i32;
    fn AudioDeviceStop(device: u32, id: usize) -> i32;
    fn AudioDeviceDestroyIOProcID(device: u32, id: usize) -> i32;
}

const FRAMES: usize = 1024;
struct Chunk {
    len: usize,
    samples: [f32; FRAMES],
}

// Core Audio owns the input only until this callback returns. Copy samples
// into a bounded queue and keep Speech, Objective-C and the store off this thread.
unsafe extern "C" fn receive(
    _: u32,
    _: *const c_void,
    input: *const BufferList,
    _: *const c_void,
    _: *mut BufferList,
    _: *const c_void,
    context: *mut c_void,
) -> i32 {
    if input.is_null() || (*input).count == 0 || context.is_null() {
        return 0;
    }
    let tx = &*context.cast::<SyncSender<Chunk>>();
    let buffers =
        std::slice::from_raw_parts(std::ptr::addr_of!((*input).first), (*input).count as usize);
    let first = &buffers[0];
    if first.data.is_null() || !(1..=2).contains(&first.channels) {
        return 0;
    }
    let a = std::slice::from_raw_parts(first.data, first.bytes as usize / 4);
    let right = buffers
        .get(1)
        .filter(|b| b.channels == 1 && !b.data.is_null() && b.bytes == first.bytes)
        .map(|b| std::slice::from_raw_parts(b.data, a.len()));
    let stride = first.channels as usize;
    let frames = a.len() / stride;
    for start in (0..frames).step_by(FRAMES) {
        let mut part = Chunk {
            len: (frames - start).min(FRAMES),
            samples: [0.0; FRAMES],
        };
        for (offset, sample) in part.samples[..part.len].iter_mut().enumerate() {
            let i = start + offset;
            *sample = if stride == 2 {
                (a[i * 2] + a[i * 2 + 1]) * 0.5
            } else if let Some(b) = right {
                (a[i] + b[i]) * 0.5
            } else {
                a[i]
            };
        }
        if tx.try_send(part).is_err() {
            break;
        }
    }
    0
}

pub(crate) struct CallAudio {
    tap: SystemAudioTapHandle,
    proc_id: usize,
    // Stable address for Core Audio until the IOProc is unregistered.
    sender: Option<Box<SyncSender<Chunk>>>,
    worker: Option<JoinHandle<()>>,
}

impl CallAudio {
    pub fn start(
        processes: &[u32],
        mut consume: impl FnMut(f64, &[f32]) + Send + 'static,
    ) -> Result<Self, String> {
        let tap = SystemAudioTapHandle::create(processes)?;
        let format = tap.effective_format;
        let rate = format.m_sample_rate;
        if format.m_format_id != u32::from_be_bytes(*b"lpcm")
            || format.m_bits_per_channel != 32
            || format.m_format_flags & 1 == 0
            || !rate.is_finite()
            || rate <= 0.0
        {
            return Err("Unsupported call audio format.".into());
        }
        let (tx, rx) = sync_channel::<Chunk>(64);
        let worker = std::thread::Builder::new()
            .name("earshot.call-audio".into())
            .spawn(move || {
                while let Ok(part) = rx.recv() {
                    consume(rate, &part.samples[..part.len]);
                }
            })
            .map_err(|e| e.to_string())?;
        let mut sender = Box::new(tx);
        let mut proc_id = 0;
        let status = unsafe {
            AudioDeviceCreateIOProcID(
                tap.device_id,
                receive,
                std::ptr::from_mut(&mut *sender).cast(),
                &mut proc_id,
            )
        };
        if status != 0 {
            return Err(format!("Could not attach call audio ({status})."));
        }
        let capture = Self {
            tap,
            proc_id,
            sender: Some(sender),
            worker: Some(worker),
        };
        let status = unsafe { AudioDeviceStart(capture.tap.device_id, proc_id) };
        if status != 0 {
            return Err(format!("Could not start call audio ({status})."));
        }
        Ok(capture)
    }
}

impl Drop for CallAudio {
    fn drop(&mut self) {
        unsafe {
            AudioDeviceStop(self.tap.device_id, self.proc_id);
            AudioDeviceDestroyIOProcID(self.tap.device_id, self.proc_id);
        }
        self.sender.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_stereo_before_core_audio_reclaims_its_buffer() {
        let (mut tx, rx) = sync_channel::<Chunk>(3);
        let mut stereo = [0.25f32, 0.75].repeat(FRAMES + 3);
        let list = BufferList {
            count: 1,
            first: Buffer {
                channels: 2,
                bytes: stereo.len() as u32 * 4,
                data: stereo.as_ptr(),
            },
        };
        unsafe {
            receive(
                0,
                std::ptr::null(),
                &list,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::from_mut(&mut tx).cast(),
            );
        }
        stereo.fill(0.0);
        for n in [FRAMES, 3] {
            let chunk = rx.try_recv().unwrap();
            assert_eq!(chunk.len, n);
            assert!(chunk.samples[..n].iter().all(|v| *v == 0.5));
        }
    }
}
