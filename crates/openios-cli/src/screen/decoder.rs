//! HEVC to NV12. On Windows this is the Media Foundation HEVC decoder (a
//! synchronous software MFT); there is no decoder on other systems yet.

use super::nv12::Nv12;

/// Why decoding is not possible or stopped.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    #[error("screen decoding is only implemented on Windows")]
    #[cfg_attr(windows, allow(dead_code))]
    Unsupported,
    #[error(
        "this PC has no HEVC decoder: install \"HEVC Video Extensions\" from the Microsoft Store"
    )]
    NoDecoder,
    #[error("the video decoder failed: {0}")]
    Failed(String),
}

#[cfg(not(windows))]
pub use other::Decoder;
#[cfg(windows)]
pub use windows_mf::Decoder;

#[cfg(not(windows))]
mod other {
    use super::*;

    /// Placeholder that always says decoding is not available.
    pub struct Decoder;

    impl Decoder {
        pub fn new() -> Result<Self, DecodeError> {
            Err(DecodeError::Unsupported)
        }
        pub fn decode(&mut self, _annex_b: &[u8]) -> Result<Vec<Nv12>, DecodeError> {
            Err(DecodeError::Unsupported)
        }
        pub fn reset(&mut self) {}
    }
}

#[cfg(windows)]
mod windows_mf {
    use super::*;
    use windows::core::{Interface, GUID};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

    /// The window sizes the decoder is given before it has seen a picture.
    const PLACEHOLDER: (u32, u32) = (1280, 720);

    fn fail(what: &str, e: windows::core::Error) -> DecodeError {
        DecodeError::Failed(format!("{what}: {e}"))
    }

    pub struct Decoder {
        transform: IMFTransform,
        /// Rows, stride and visible size of the current output type.
        stride: usize,
        size: (u32, u32),
        time: i64,
        provides_samples: bool,
        output_size: u32,
    }

    fn pack(w: u32, h: u32) -> u64 {
        u64::from(w) << 32 | u64::from(h)
    }

    impl Decoder {
        pub fn new() -> Result<Self, DecodeError> {
            // SAFETY: plain COM / Media Foundation start-up calls; every
            // pointer below is owned by this function and checked.
            unsafe {
                // Already initialised on this thread is fine (S_FALSE / mode change).
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| fail("MFStartup", e))?;
                let input = MFT_REGISTER_TYPE_INFO {
                    guidMajorType: MFMediaType_Video,
                    guidSubtype: MFVideoFormat_HEVC,
                };
                let output = MFT_REGISTER_TYPE_INFO {
                    guidMajorType: MFMediaType_Video,
                    guidSubtype: MFVideoFormat_NV12,
                };
                let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
                let mut count = 0u32;
                MFTEnumEx(
                    MFT_CATEGORY_VIDEO_DECODER,
                    MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                    Some(&input),
                    Some(&output),
                    &mut activates,
                    &mut count,
                )
                .map_err(|e| fail("MFTEnumEx", e))?;
                if activates.is_null() || count == 0 {
                    return Err(DecodeError::NoDecoder);
                }
                let list = std::slice::from_raw_parts(activates, count as usize);
                let mut found = None;
                for activate in list.iter().flatten() {
                    if let Ok(t) = activate.ActivateObject::<IMFTransform>() {
                        found = Some(t);
                        break;
                    }
                }
                CoTaskMemFree(Some(activates as *const _));
                let transform = found.ok_or(DecodeError::NoDecoder)?;

                if let Ok(attrs) = transform.GetAttributes() {
                    let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
                }
                let mut me = Self {
                    transform,
                    stride: 0,
                    size: PLACEHOLDER,
                    time: 0,
                    provides_samples: false,
                    output_size: 0,
                };
                me.set_input_type()?;
                me.set_output_type()?;
                me.start()?;
                Ok(me)
            }
        }

        unsafe fn set_input_type(&mut self) -> Result<(), DecodeError> {
            let t = MFCreateMediaType().map_err(|e| fail("media type", e))?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|e| fail("input type", e))?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_HEVC)
                .map_err(|e| fail("input type", e))?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pack(PLACEHOLDER.0, PLACEHOLDER.1))
                .map_err(|e| fail("input type", e))?;
            self.transform
                .SetInputType(0, &t, 0)
                .map_err(|e| fail("SetInputType", e))
        }

        /// Picks NV12 from the types the decoder offers and reads its size.
        unsafe fn set_output_type(&mut self) -> Result<(), DecodeError> {
            let mut index = 0;
            loop {
                let t = self
                    .transform
                    .GetOutputAvailableType(0, index)
                    .map_err(|e| fail("no NV12 output", e))?;
                index += 1;
                let sub: GUID = t.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
                if sub != MFVideoFormat_NV12 {
                    continue;
                }
                self.transform
                    .SetOutputType(0, &t, 0)
                    .map_err(|e| fail("SetOutputType", e))?;
                let packed = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(pack(0, 0));
                let (w, h) = ((packed >> 32) as u32, packed as u32);
                if w > 0 && h > 0 {
                    self.size = (w, h);
                }
                self.stride = t
                    .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                    .map(|s| s as i32 as isize)
                    .map(|s| s.unsigned_abs())
                    .unwrap_or(self.size.0 as usize);
                if self.stride < self.size.0 as usize {
                    self.stride = self.size.0 as usize;
                }
                let info = self
                    .transform
                    .GetOutputStreamInfo(0)
                    .map_err(|e| fail("output info", e))?;
                self.provides_samples = info.dwFlags
                    & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32
                        | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32)
                    != 0;
                self.output_size = info.cbSize;
                return Ok(());
            }
        }

        unsafe fn start(&mut self) -> Result<(), DecodeError> {
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|e| fail("begin streaming", e))?;
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(|e| fail("start of stream", e))
        }

        /// Forgets pending frames (after a stall); the next key frame restarts.
        pub fn reset(&mut self) {
            // SAFETY: a message to a live transform.
            unsafe {
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
                let _ = self.start();
            }
        }

        /// Feeds one access unit (Annex B) and returns the pictures that came out.
        pub fn decode(&mut self, annex_b: &[u8]) -> Result<Vec<Nv12>, DecodeError> {
            // SAFETY: the buffer is locked, written within its length and
            // unlocked; samples are owned COM objects.
            unsafe {
                let buffer = MFCreateMemoryBuffer(annex_b.len() as u32)
                    .map_err(|e| fail("input buffer", e))?;
                let mut ptr = std::ptr::null_mut();
                buffer
                    .Lock(&mut ptr, None, None)
                    .map_err(|e| fail("lock input", e))?;
                std::ptr::copy_nonoverlapping(annex_b.as_ptr(), ptr, annex_b.len());
                buffer.Unlock().map_err(|e| fail("unlock input", e))?;
                buffer
                    .SetCurrentLength(annex_b.len() as u32)
                    .map_err(|e| fail("input length", e))?;
                let sample = MFCreateSample().map_err(|e| fail("input sample", e))?;
                sample
                    .AddBuffer(&buffer)
                    .map_err(|e| fail("input sample", e))?;
                self.time += 166_666;
                let _ = sample.SetSampleTime(self.time);
                match self.transform.ProcessInput(0, &sample, 0) {
                    Ok(()) => {}
                    // The decoder wants its output drained first; do that and retry.
                    Err(e) if e.code() == MF_E_NOTACCEPTING => {
                        let mut out = self.drain()?;
                        self.transform
                            .ProcessInput(0, &sample, 0)
                            .map_err(|e| fail("ProcessInput", e))?;
                        out.extend(self.drain()?);
                        return Ok(out);
                    }
                    Err(e) => return Err(fail("ProcessInput", e)),
                }
                self.drain()
            }
        }

        unsafe fn drain(&mut self) -> Result<Vec<Nv12>, DecodeError> {
            let mut pictures = Vec::new();
            loop {
                let own = if self.provides_samples {
                    None
                } else {
                    let size = self.output_size.max(self.stride as u32 * self.size.1 * 2);
                    let buffer = MFCreateMemoryBuffer(size).map_err(|e| fail("out buffer", e))?;
                    let sample = MFCreateSample().map_err(|e| fail("out sample", e))?;
                    sample
                        .AddBuffer(&buffer)
                        .map_err(|e| fail("out sample", e))?;
                    Some(sample)
                };
                let mut out = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: std::mem::ManuallyDrop::new(own),
                    dwStatus: 0,
                    pEvents: std::mem::ManuallyDrop::new(None),
                }];
                let mut status = 0u32;
                let result = self.transform.ProcessOutput(0, &mut out, &mut status);
                let sample = std::mem::ManuallyDrop::take(&mut out[0].pSample);
                let _events = std::mem::ManuallyDrop::take(&mut out[0].pEvents);
                match result {
                    Ok(()) => {
                        if let Some(sample) = sample {
                            if let Some(p) = self.read(&sample)? {
                                pictures.push(p);
                            }
                        }
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(pictures),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        self.set_output_type()?;
                    }
                    Err(e) => return Err(fail("ProcessOutput", e)),
                }
            }
        }

        unsafe fn read(&self, sample: &IMFSample) -> Result<Option<Nv12>, DecodeError> {
            let buffer = sample
                .ConvertToContiguousBuffer()
                .map_err(|e| fail("output buffer", e))?;
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            buffer
                .Lock(&mut ptr, None, Some(&mut len))
                .map_err(|e| fail("lock output", e))?;
            let data = std::slice::from_raw_parts(ptr, len as usize).to_vec();
            let _ = buffer.Unlock();
            // The UV plane follows the Y plane's rows (the coded height).
            let stride = self.stride.max(1);
            let rows = self.size.1 as usize;
            let picture = Nv12 {
                data,
                stride,
                width: self.size.0,
                height: self.size.1,
                rows,
            };
            Ok(picture.is_valid().then_some(picture))
        }
    }

    impl Drop for Decoder {
        fn drop(&mut self) {
            // SAFETY: balances MFStartup in `new`.
            unsafe {
                let _ = self
                    .transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                let _ = MFShutdown();
            }
        }
    }

    // The decoder is used from one thread only.
    #[allow(dead_code)]
    fn _assert_interface<T: Interface>() {}
}
