//! Captures one display with ScreenCaptureKit, keeping only the newest frame.
#![allow(unsafe_code)]

use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess, kCGColorSpaceSRGB};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{CVImageBuffer, kCVPixelFormatType_32BGRA};
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamOutput,
    SCStreamOutputType,
};

/// Moves an Apple object between threads.
struct Shared<T>(T);
// SAFETY: used only for CVImageBuffer and ScreenCaptureKit objects, whose reference counts are
// atomic and which we only read after handing them over.
unsafe impl<T> Send for Shared<T> {}

impl<T> Shared<T> {
    fn into_inner(self) -> T {
        self.0
    }
}

#[derive(Default)]
struct Slot {
    frame: Option<Shared<CFRetained<CVImageBuffer>>>,
    stopped: Option<String>,
}

type Mailbox = Arc<(Mutex<Slot>, Condvar)>;

define_class!(
    // SAFETY: NSObject has no subclassing requirements and Receiver has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "FlyLcd7CaptureReceiver"]
    #[ivars = Mailbox]
    struct Receiver;

    unsafe impl NSObjectProtocol for Receiver {}

    unsafe impl SCStreamOutput for Receiver {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn output(&self, _: &SCStream, sample: &CMSampleBuffer, _: SCStreamOutputType) {
            // A sample that only reports "nothing changed" has no image.
            if let Some(image) = unsafe { sample.image_buffer() } {
                self.post(|slot| slot.frame = Some(Shared(image)));
            }
        }
    }

    unsafe impl SCStreamDelegate for Receiver {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _: &SCStream, error: &NSError) {
            self.post(|slot| slot.stopped = Some(error.localizedDescription().to_string()));
        }
    }
);

impl Receiver {
    fn new(mailbox: Mailbox) -> Retained<Self> {
        let this = Self::alloc().set_ivars(mailbox);
        unsafe { msg_send![super(this), init] }
    }

    fn post(&self, change: impl FnOnce(&mut Slot)) {
        let (slot, ready) = &**self.ivars();
        change(&mut slot.lock().unwrap());
        ready.notify_one();
    }
}

pub struct Capture {
    stream: Retained<SCStream>,
    mailbox: Mailbox,
    _receiver: Retained<Receiver>,
}

/// Returns whether Screen Recording is allowed. macOS shows its prompt the first time.
pub fn request_permission() -> bool {
    CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess()
}

pub fn has_permission() -> bool {
    CGPreflightScreenCaptureAccess()
}

impl Capture {
    pub fn start(display_id: u32, width: u16, height: u16, fps: u16) -> Result<Self, String> {
        let display = find_display(display_id)?;
        let mailbox = Mailbox::default();
        let receiver = Receiver::new(mailbox.clone());
        // SAFETY: valid objects throughout, and each argument has its documented type.
        unsafe {
            let config = SCStreamConfiguration::new();
            config.setWidth(width.into());
            config.setHeight(height.into());
            config.setMinimumFrameInterval(CMTime::new(1, fps.into()));
            config.setPixelFormat(kCVPixelFormatType_32BGRA);
            config.setColorSpaceName(kCGColorSpaceSRGB);
            config.setShowsCursor(true);
            config.setQueueDepth(3);
            let filter =
                SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &display, &NSArray::new());
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                Some(ProtocolObject::from_ref(&*receiver)),
            );
            let queue = DispatchQueue::new("fly-lcd7.capture", None);
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*receiver),
                    SCStreamOutputType::Screen,
                    Some(&queue),
                )
                .map_err(|e| e.localizedDescription().to_string())?;

            let (tx, rx) = mpsc::channel();
            let started = RcBlock::new(move |error: *mut NSError| {
                let _ = tx.send(error.as_ref().map(|e| e.localizedDescription().to_string()));
            });
            stream.startCaptureWithCompletionHandler(Some(&started));
            match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(None) => Ok(Self { stream, mailbox, _receiver: receiver }),
                Ok(Some(error)) => Err(format!("screen capture did not start: {error}")),
                Err(_) => Err("screen capture did not start in time".into()),
            }
        }
    }

    /// Waits for a new frame. `None` means nothing on the display changed.
    pub fn next(&self, timeout: Duration) -> Result<Option<CFRetained<CVImageBuffer>>, String> {
        let (slot, ready) = &*self.mailbox;
        let (mut slot, _) = ready
            .wait_timeout_while(slot.lock().unwrap(), timeout, |s| s.frame.is_none() && s.stopped.is_none())
            .unwrap();
        match slot.stopped.take() {
            Some(error) => Err(format!("screen capture stopped: {error}")),
            None => Ok(slot.frame.take().map(Shared::into_inner)),
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe { self.stream.stopCaptureWithCompletionHandler(None) };
    }
}

/// Retries for up to 5 seconds, because ScreenCaptureKit can be slow to list a new display.
fn find_display(id: u32) -> Result<Retained<SCDisplay>, String> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (tx, rx) = mpsc::channel();
        let done = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: both pointers are valid or null for the duration of the call.
            let result = unsafe {
                match (Retained::retain(content), error.as_ref()) {
                    (Some(content), _) => Ok(Shared(content)),
                    (None, Some(e)) => Err(e.localizedDescription().to_string()),
                    (None, None) => Err("unknown error".into()),
                }
            };
            let _ = tx.send(result);
        });
        unsafe {
            SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
                false, false, &done,
            );
        }
        let content = rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| "macOS did not list the displays in time".to_string())?
            .map_err(|e| format!("cannot list displays: {e}"))?
            .into_inner();
        if let Some(display) = unsafe { content.displays() }.iter().find(|d| unsafe { d.displayID() } == id) {
            return Ok(display);
        }
        if Instant::now() > deadline {
            return Err("the virtual display did not appear in screen capture".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}
