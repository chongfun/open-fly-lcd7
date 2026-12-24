//! The menu bar icon: status, brightness, touch permission and Quit.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::sync::mpsc::{self, Sender};

use fly_lcd7_core::protocol::Brightness;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSColor, NSFont, NSFontWeightRegular, NSFontWeightSemibold, NSImage,
    NSImageView, NSLineBreakMode, NSMenu, NSMenuDelegate, NSMenuItem, NSSlider, NSStatusBar, NSStatusItem,
    NSTextAlignment, NSTextField, NSVariableStatusItemLength, NSView,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, ns_string};

use crate::state::{STATE, log};
use crate::touch_input;

/// The lowest brightness the slider can set. The screen is still readable at this level.
const DIMMEST: i32 = 10;

const WIDTH: f64 = 250.0;
/// Aligns custom rows with standard menu items.
const MARGIN: f64 = 14.0;

struct Items {
    header: Retained<NSMenuItem>,
    brightness_item: Retained<NSMenuItem>,
    brightness_separator: Retained<NSMenuItem>,
    percent: RefCell<Option<Retained<NSTextField>>>,
    touch: Retained<NSMenuItem>,
    brightness: Sender<i32>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and Controller has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FlyLcd7MenuController"]
    #[ivars = Items]
    struct Controller;

    unsafe impl NSObjectProtocol for Controller {}

    unsafe impl NSMenuDelegate for Controller {
        #[unsafe(method(menuWillOpen:))]
        fn will_open(&self, _: &NSMenu) {
            let items = self.ivars();
            items.header.setView(Some(&header_row(&STATE.status(), self.mtm())));
            items.touch.setHidden(touch_input::has_permission());
            let brightness = STATE.brightness();
            // Hide the slider while the panel is disconnected.
            items.brightness_item.setHidden(brightness.is_none());
            items.brightness_separator.setHidden(brightness.is_none());
            if let Some(b) = brightness {
                // On macOS 27 a slider stops responding once its menu closes, so make a new one.
                items.brightness_item.setView(Some(&self.brightness_row(b)));
            }
        }
    }

    impl Controller {
        #[unsafe(method(brightnessChanged:))]
        fn brightness_changed(&self, slider: &NSSlider) {
            let value = (slider.integerValue() as i32).max(DIMMEST);
            self.show_brightness(value);
            let _ = self.ivars().brightness.send(value);
        }

        #[unsafe(method(allowTouch:))]
        fn allow_touch(&self, _: &NSMenuItem) {
            touch_input::request_permission();
        }
    }
);

impl Controller {
    fn brightness_row(&self, brightness: Brightness) -> Retained<NSView> {
        let mtm = self.mtm();
        // SAFETY: brightnessChanged: exists on self and takes the slider as its only argument.
        let slider = unsafe {
            NSSlider::sliderWithValue_minValue_maxValue_target_action(
                f64::from(brightness.value),
                0.0,
                f64::from(brightness.max),
                Some(self),
                Some(sel!(brightnessChanged:)),
                mtm,
            )
        };
        slider.setContinuous(true);
        slider.setFrame(rect(MARGIN + 20.0, 4.0, WIDTH - 2.0 * MARGIN - 42.0, 22.0));
        let _: () = unsafe { msg_send![&*slider, setAccessibilityLabel: ns_string!("Panel brightness")] };

        let row = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, WIDTH, 50.0));
        row.addSubview(&title("Brightness", rect(MARGIN, 30.0, 120.0, 17.0), mtm));
        let percent = detail("", rect(WIDTH - MARGIN - 50.0, 31.0, 50.0, 14.0), mtm);
        percent.setAlignment(NSTextAlignment::Right);
        row.addSubview(&percent);
        for (symbol, x) in [("sun.min", MARGIN - 2.0), ("sun.max", WIDTH - MARGIN - 16.0)] {
            let symbol = NSString::from_str(symbol);
            if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(&symbol, None) {
                let icon = NSImageView::imageViewWithImage(&image, mtm);
                icon.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                icon.setFrame(rect(x, 6.0, 18.0, 18.0));
                row.addSubview(&icon);
            }
        }
        row.addSubview(&slider);
        self.ivars().percent.replace(Some(percent));
        self.show_brightness(brightness.value);
        row
    }

    fn show_brightness(&self, value: i32) {
        if let Some(percent) = &*self.ivars().percent.borrow() {
            percent.setStringValue(&NSString::from_str(&format!("{value}%")));
        }
    }
}

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

/// The app's name with the status under it.
fn header_row(status: &str, mtm: MainThreadMarker) -> Retained<NSView> {
    let width = WIDTH - 2.0 * MARGIN;
    let row = NSView::initWithFrame(NSView::alloc(mtm), rect(0.0, 0.0, WIDTH, 40.0));
    row.addSubview(&title("FLY LCD7", rect(MARGIN, 20.0, width, 17.0), mtm));
    let status_label = detail(status, rect(MARGIN, 5.0, width, 14.0), mtm);
    status_label.setToolTip(Some(&NSString::from_str(status))); // errors can be too long to fit
    row.addSubview(&status_label);
    row
}

fn title(text: &str, frame: NSRect, mtm: MainThreadMarker) -> Retained<NSTextField> {
    // SAFETY: a constant defined by AppKit.
    let font = NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold });
    label(text, &font, &NSColor::labelColor(), frame, mtm)
}

fn detail(text: &str, frame: NSRect, mtm: MainThreadMarker) -> Retained<NSTextField> {
    // SAFETY: a constant defined by AppKit.
    let font = NSFont::monospacedDigitSystemFontOfSize_weight(11.0, unsafe { NSFontWeightRegular });
    label(text, &font, &NSColor::secondaryLabelColor(), frame, mtm)
}

fn label(text: &str, font: &NSFont, color: &NSColor, frame: NSRect, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    label.setFont(Some(font));
    label.setTextColor(Some(color));
    label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    label.setFrame(frame);
    label
}

/// Owns the menu bar icon. Dropping this removes it.
pub struct MenuBar {
    _item: Retained<NSStatusItem>,
    _controller: Retained<Controller>,
}

impl MenuBar {
    pub fn new(mtm: MainThreadMarker) -> Self {
        NSApplication::sharedApplication(mtm).setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let text = |title: &str| {
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(title));
            item
        };
        let header = text("");
        let brightness_item = text("");
        let brightness_separator = NSMenuItem::separatorItem(mtm);
        let touch = text("Allow Touch Input...");
        let quit = text("Quit FLY LCD7");
        quit.setKeyEquivalent(ns_string!("q"));

        let items = Items {
            header: header.clone(),
            brightness_item: brightness_item.clone(),
            brightness_separator: brightness_separator.clone(),
            percent: RefCell::new(None),
            touch: touch.clone(),
            brightness: brightness_thread(),
        };
        let controller = Controller::alloc(mtm).set_ivars(items);
        let controller: Retained<Controller> = unsafe { msg_send![super(controller), init] };
        // SAFETY: each action exists on its target and takes the sender as its only argument.
        unsafe {
            touch.setTarget(Some(&controller));
            touch.setAction(Some(sel!(allowTouch:)));
            quit.setAction(Some(sel!(terminate:)));
        }

        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let separator = NSMenuItem::separatorItem(mtm);
        for item in [&header, &separator, &brightness_item, &brightness_separator, &touch, &quit] {
            menu.addItem(item);
        }
        menu.setDelegate(Some(ProtocolObject::from_ref(&*controller)));

        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            let name = "FLY LCD7";
            let label = NSString::from_str(name);
            match NSImage::imageWithSystemSymbolName_accessibilityDescription(ns_string!("display"), Some(&label)) {
                Some(image) => button.setImage(Some(&image)),
                None => button.setTitle(&label),
            }
        }
        item.setMenu(Some(&menu));
        Self { _item: item, _controller: controller }
    }
}

/// Sends brightness changes to the panel from its own thread. If several are waiting, it sends
/// only the newest.
fn brightness_thread() -> Sender<i32> {
    let (tx, rx) = mpsc::channel::<i32>();
    std::thread::spawn(move || {
        while let Ok(mut value) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                value = newer;
            }
            if let Some(controls) = STATE.controls() {
                match controls.set_brightness(value) {
                    Ok(()) => STATE.set_brightness(value),
                    Err(e) => log(format!("cannot set the brightness: {e}")),
                }
            }
        }
    });
    tx
}
