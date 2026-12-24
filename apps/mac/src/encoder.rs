//! JPEG encoding with VideoToolbox.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};
use std::sync::Mutex;

use objc2_core_foundation::{CFNumber, CFRetained, CFType, kCFBooleanTrue};
use objc2_core_media::{CMSampleBuffer, CMTime, kCMTimeInvalid, kCMVideoCodecType_JPEG};
use objc2_core_video::CVImageBuffer;
use objc2_video_toolbox::{
    VTCompressionSession, VTEncodeInfoFlags, VTSessionSetProperty, kVTCompressionPropertyKey_Quality,
    kVTCompressionPropertyKey_RealTime,
};

type Output = Mutex<Result<Vec<u8>, String>>;

pub struct Encoder {
    session: CFRetained<VTCompressionSession>,
    output: Box<Output>, // boxed so the callback's pointer to it stays valid when Encoder moves
    quality: u8,
    max_len: usize,
    frames: i64,
}

unsafe extern "C-unwind" fn on_encoded(
    output: *mut c_void,
    _: *mut c_void,
    status: i32,
    _: VTEncodeInfoFlags,
    sample: *mut CMSampleBuffer,
) {
    // SAFETY: `output` is Encoder::output, which outlives the session. `sample` is valid or null.
    let (output, sample) = unsafe { (&*output.cast::<Output>(), sample.as_ref()) };
    *output.lock().unwrap() = match sample {
        Some(sample) if status == 0 => copy_data(sample),
        _ => Err(format!("JPEG encoder failed ({status})")),
    };
}

fn copy_data(sample: &CMSampleBuffer) -> Result<Vec<u8>, String> {
    // SAFETY: the buffer is exactly as long as the copy.
    unsafe {
        let block = sample.data_buffer().ok_or("JPEG encoder returned no data")?;
        let mut data = vec![0u8; block.data_length()];
        let to = NonNull::new(data.as_mut_ptr().cast()).ok_or("JPEG encoder returned no data")?;
        match block.copy_data_bytes(0, data.len(), to) {
            0 => Ok(data),
            status => Err(format!("could not read the JPEG ({status})")),
        }
    }
}

impl Encoder {
    pub fn new(width: u16, height: u16, quality: u8, max_len: usize) -> Result<Self, String> {
        let output: Box<Output> = Box::new(Mutex::new(Err("no frame yet".into())));
        let mut session = null_mut();
        // SAFETY: `output` outlives the session, which Drop invalidates first.
        let status = unsafe {
            VTCompressionSession::create(
                None,
                width.into(),
                height.into(),
                kCMVideoCodecType_JPEG,
                None,
                None,
                None,
                Some(on_encoded),
                (&raw const *output).cast_mut().cast(),
                NonNull::from(&mut session),
            )
        };
        let session = NonNull::new(session)
            .filter(|_| status == 0)
            .ok_or_else(|| format!("no JPEG encoder available ({status})"))?;
        // SAFETY: create returns a +1 reference.
        let session = unsafe { CFRetained::from_raw(session) };
        let encoder = Self { session, output, quality, max_len, frames: 0 };
        // SAFETY: a CFBoolean is the documented type for this key.
        unsafe { encoder.set(kVTCompressionPropertyKey_RealTime, kCFBooleanTrue.map(|b| b.as_ref()))? };
        encoder.set_quality(quality)?;
        Ok(encoder)
    }

    /// Encodes one picture. If it is over the panel's size limit, retries at lower quality.
    pub fn encode(&mut self, image: &CVImageBuffer) -> Result<Vec<u8>, String> {
        let mut quality = self.quality;
        let mut jpeg = self.encode_once(image)?;
        while jpeg.len() > self.max_len && quality > 20 {
            quality = quality.saturating_sub(10).max(20);
            self.set_quality(quality)?;
            jpeg = self.encode_once(image)?;
        }
        if quality != self.quality {
            self.set_quality(self.quality)?;
        }
        Ok(jpeg)
    }

    fn encode_once(&mut self, image: &CVImageBuffer) -> Result<Vec<u8>, String> {
        self.frames += 1;
        // SAFETY: every object is valid, and complete_frames waits for the callback.
        let status = unsafe {
            let time = CMTime::new(self.frames, 60);
            match self.session.encode_frame(image, time, kCMTimeInvalid, None, null_mut(), null_mut()) {
                0 => self.session.complete_frames(kCMTimeInvalid),
                status => status,
            }
        };
        if status != 0 {
            return Err(format!("JPEG encoder failed ({status})"));
        }
        std::mem::replace(&mut *self.output.lock().unwrap(), Err("JPEG encoder dropped the frame".into()))
    }

    fn set_quality(&self, quality: u8) -> Result<(), String> {
        let value = CFNumber::new_f64(f64::from(quality) / 100.0);
        // SAFETY: a CFNumber from 0 to 1 is the documented type for this key.
        unsafe { self.set(kVTCompressionPropertyKey_Quality, Some(&value)) }
    }

    /// # Safety
    /// `value` must have the type documented for `key`.
    unsafe fn set(&self, key: &objc2_core_foundation::CFString, value: Option<&CFType>) -> Result<(), String> {
        match unsafe { VTSessionSetProperty(&self.session, key, value) } {
            0 => Ok(()),
            status => Err(format!("could not set {key} on the JPEG encoder ({status})")),
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: after this returns, the callback no longer runs, so `output` can be freed.
        unsafe { self.session.invalidate() };
    }
}
