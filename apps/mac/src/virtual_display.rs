//! A virtual monitor made with CoreGraphics' private `CGVirtualDisplay` classes.
//!
//! Apple does not document these classes and could change them in any macOS release. This module
//! looks them up at run time and returns an error if one is missing.
#![allow(unsafe_code)]

use dispatch2::DispatchQueue;
use objc2::msg_send;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{CGPoint, CGSize};
use objc2_foundation::{NSArray, NSString};

pub struct Spec<'a> {
    pub name: &'a str,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub size_mm: (f64, f64),
    pub vendor: u32,
    pub product: u32,
    pub serial: u32,
}

/// The monitor exists for as long as this value does.
pub struct VirtualDisplay {
    display: Retained<AnyObject>,
}

fn class(name: &'static std::ffi::CStr) -> Result<&'static AnyClass, String> {
    AnyClass::get(name).ok_or_else(|| format!("this macOS version has no {}", name.to_string_lossy()))
}

impl VirtualDisplay {
    pub fn new(spec: &Spec) -> Result<Self, String> {
        let descriptor_class = class(c"CGVirtualDisplayDescriptor")?;
        let mode_class = class(c"CGVirtualDisplayMode")?;
        let settings_class = class(c"CGVirtualDisplaySettings")?;
        let display_class = class(c"CGVirtualDisplay")?;

        // SAFETY: selectors and argument types match the classes' runtime type encodings on
        // macOS 27, which objc2 also checks in debug builds.
        unsafe {
            let descriptor: Retained<AnyObject> = msg_send![descriptor_class, new];
            let _: () = msg_send![&*descriptor, setQueue: DispatchQueue::main()];
            let _: () = msg_send![&*descriptor, setName: &*NSString::from_str(spec.name)];
            let _: () = msg_send![&*descriptor, setMaxPixelsWide: spec.width];
            let _: () = msg_send![&*descriptor, setMaxPixelsHigh: spec.height];
            let _: () = msg_send![&*descriptor, setSizeInMillimeters: CGSize::new(spec.size_mm.0, spec.size_mm.1)];
            let _: () = msg_send![&*descriptor, setVendorID: spec.vendor];
            let _: () = msg_send![&*descriptor, setProductID: spec.product];
            let _: () = msg_send![&*descriptor, setSerialNum: spec.serial];
            // sRGB
            let _: () = msg_send![&*descriptor, setRedPrimary: CGPoint::new(0.64, 0.33)];
            let _: () = msg_send![&*descriptor, setGreenPrimary: CGPoint::new(0.30, 0.60)];
            let _: () = msg_send![&*descriptor, setBluePrimary: CGPoint::new(0.15, 0.06)];
            let _: () = msg_send![&*descriptor, setWhitePoint: CGPoint::new(0.3127, 0.3290)];

            let display: Allocated<AnyObject> = msg_send![display_class, alloc];
            let display: Option<Retained<AnyObject>> = msg_send![display, initWithDescriptor: &*descriptor];
            let display = display.ok_or("macOS refused to create the virtual display")?;

            let mode: Allocated<AnyObject> = msg_send![mode_class, alloc];
            let mode: Option<Retained<AnyObject>> =
                msg_send![mode, initWithWidth: spec.width, height: spec.height, refreshRate: spec.fps];
            let mode = mode.ok_or("macOS refused the display mode")?;

            let settings: Retained<AnyObject> = msg_send![settings_class, new];
            let _: () = msg_send![&*settings, setHiDPI: 0u32];
            let _: () = msg_send![&*settings, setModes: &*NSArray::from_retained_slice(&[mode])];
            let applied: bool = msg_send![&*display, applySettings: &*settings];
            if !applied {
                return Err("macOS refused the virtual display's settings".into());
            }
            Ok(Self { display })
        }
    }

    pub fn id(&self) -> u32 {
        // SAFETY: a read-only property returning CGDirectDisplayID.
        unsafe { msg_send![&*self.display, displayID] }
    }
}
