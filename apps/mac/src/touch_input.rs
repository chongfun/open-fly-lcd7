//! Reads the touchscreen with IOHIDManager and posts mouse events. This runs on its own thread
//! because the app's own menu blocks the main thread while a finger is on it.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};
use std::sync::Once;
use std::time::{Duration, Instant};

use fly_lcd7_core::protocol;
use fly_lcd7_core::touch::{self, Action, Gestures};
use objc2_core_foundation::{
    CFDictionary, CFNumber, CFRetained, CFRunLoop, CFRunLoopRunResult, CFString, CGPoint, kCFRunLoopDefaultMode,
};
use objc2_core_graphics::{
    CGDisplayBounds, CGEvent, CGEventField, CGEventTapLocation, CGEventType, CGMouseButton, CGPreflightPostEventAccess,
    CGRequestPostEventAccess, CGScrollEventUnit,
};
use objc2_foundation::{NSUserDefaults, ns_string};
use objc2_io_kit::{
    IOHIDAccessType, IOHIDCheckAccess, IOHIDDevice, IOHIDManager, IOHIDReportType, IOHIDRequestType, IOReturn,
};

use crate::state::{STATE, log};

thread_local!(static GESTURES: RefCell<Gestures> = RefCell::default());
static FIRST_REPORT: Once = Once::new();
static FIRST_BLOCKED: Once = Once::new();

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    safe fn AXIsProcessTrusted() -> u8;
}

pub fn has_permission() -> bool {
    CGPreflightPostEventAccess() || AXIsProcessTrusted() != 0
}

/// Describes the touch permissions and scroll direction in one line for the log.
pub fn access_report() -> String {
    let name = |a| match a {
        IOHIDAccessType::Granted => "allowed",
        IOHIDAccessType::Denied => "denied",
        _ => "not decided",
    };
    format!(
        "touch permissions: post events {}, accessibility {}, input monitoring {}; natural scrolling {}",
        name(IOHIDCheckAccess(IOHIDRequestType::PostEvent)),
        if AXIsProcessTrusted() != 0 { "allowed" } else { "not allowed" },
        name(IOHIDCheckAccess(IOHIDRequestType::ListenEvent)),
        if natural_scrolling() { "on" } else { "off" },
    )
}

/// Shows the system's Accessibility prompt.
pub fn request_permission() -> bool {
    CGRequestPostEventAccess()
}

pub fn start() {
    std::thread::spawn(|| match open() {
        Ok(_manager) => loop {
            // Handle one report, or wake when a held finger becomes a right-click.
            let deadline = GESTURES.with_borrow(Gestures::deadline);
            let wait = deadline.map_or(3600.0, |at| at.saturating_duration_since(Instant::now()).as_secs_f64());
            if CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, wait, true) == CFRunLoopRunResult::Finished {
                std::thread::sleep(Duration::from_secs(1)); // the run loop has no sources yet
            }
            handle(|g| g.tick(Instant::now()));
        },
        Err(e) => log(e),
    });
}

/// Delivers touches to the calling thread's run loop while the manager is alive.
fn open() -> Result<CFRetained<IOHIDManager>, String> {
    let keys = ["VendorID", "ProductID"].map(CFString::from_static_str);
    let ids = [protocol::VENDOR_ID, protocol::PRODUCT_ID].map(|id| CFNumber::new_i32(id.into()));
    let matching = CFDictionary::from_slices(&[&*keys[0], &*keys[1]], &[&*ids[0], &*ids[1]]);
    let manager = IOHIDManager::new(None, 0);
    // SAFETY: the callbacks use no context and match their documented signatures.
    let status = unsafe {
        manager.set_device_matching(Some(matching.as_opaque()));
        manager.register_input_report_callback(Some(on_report), null_mut());
        manager.register_device_removal_callback(Some(on_removed), null_mut());
        let run_loop = CFRunLoop::current().ok_or("no run loop")?;
        manager.schedule_with_run_loop(&run_loop, kCFRunLoopDefaultMode.ok_or("no run loop mode")?);
        manager.open(0)
    };
    if status == 0 { Ok(manager) } else { Err(format!("cannot read the touchscreen ({status:#x})")) }
}

unsafe extern "C-unwind" fn on_report(
    _: *mut c_void,
    status: IOReturn,
    _: *mut c_void,
    _: IOHIDReportType,
    _: u32,
    report: NonNull<u8>,
    len: isize,
) {
    if status != 0 {
        return;
    }
    // SAFETY: IOKit passes a buffer of `len` bytes that stays valid until this returns.
    let report = unsafe { std::slice::from_raw_parts(report.as_ptr(), len.max(0) as usize) };
    FIRST_REPORT.call_once(|| log(format!("first touch report: {report:02x?}")));
    if let Some(contacts) = touch::parse(report) {
        handle(|g| g.update(&contacts, Instant::now()));
    }
}

unsafe extern "C-unwind" fn on_removed(_: *mut c_void, _: IOReturn, _: *mut c_void, _: NonNull<IOHIDDevice>) {
    handle(Gestures::release);
}

fn handle(step: impl FnOnce(&mut Gestures) -> Vec<Action>) {
    for action in GESTURES.with_borrow_mut(step) {
        perform(action);
    }
}

fn perform(action: Action) {
    let Some(display) = STATE.display() else { return };
    if !has_permission() {
        return FIRST_BLOCKED.call_once(|| log("tap ignored: Accessibility is not allowed"));
    }
    let bounds = CGDisplayBounds(display);
    let scale = |v: u16, from: u16, to: f64| f64::from(v.min(from - 1)) / f64::from(from - 1) * (to - 1.0);
    let point = |x, y| {
        CGPoint::new(
            bounds.origin.x + scale(x, touch::SIZE.0, bounds.size.width),
            bounds.origin.y + scale(y, touch::SIZE.1, bounds.size.height),
        )
    };
    // Move the pointer first. Menus, buttons and scrolling depend on where it is.
    match action {
        Action::Down { x, y, clicks } => {
            mouse(CGEventType::MouseMoved, point(x, y), 0);
            mouse(CGEventType::LeftMouseDown, point(x, y), clicks);
        }
        Action::Drag { x, y, clicks } => mouse(CGEventType::LeftMouseDragged, point(x, y), clicks),
        Action::Up { x, y, clicks } => mouse(CGEventType::LeftMouseUp, point(x, y), clicks),
        Action::RightClick { x, y } => {
            mouse(CGEventType::MouseMoved, point(x, y), 0);
            mouse(CGEventType::RightMouseDown, point(x, y), 1);
            mouse(CGEventType::RightMouseUp, point(x, y), 1);
        }
        Action::Scroll { x, y, dx, dy } => {
            mouse(CGEventType::MouseMoved, point(x, y), 0);
            // Positive values move the content down and right, so it follows the fingers.
            // macOS does not apply the "Natural scrolling" setting to events from apps.
            let (dx, dy) = if natural_scrolling() { (dx, dy) } else { (-dx, -dy) };
            let event = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 2, dy, dx, 0);
            CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
        }
    }
}

/// Reads the system setting on every call, so changes apply at once. A missing value means on.
fn natural_scrolling() -> bool {
    let key = ns_string!("com.apple.swipescrolldirection");
    let defaults = NSUserDefaults::standardUserDefaults();
    defaults.objectForKey(key).is_none() || defaults.boolForKey(key)
}

fn mouse(kind: CGEventType, at: CGPoint, clicks: i64) {
    let button = match kind {
        CGEventType::RightMouseDown | CGEventType::RightMouseUp => CGMouseButton::Right,
        _ => CGMouseButton::Left,
    };
    let Some(event) = CGEvent::new_mouse_event(None, kind, at, button) else {
        return log("could not create a mouse event");
    };
    if clicks > 0 {
        CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventClickState, clicks);
    }
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
}
