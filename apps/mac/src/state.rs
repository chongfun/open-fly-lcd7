//! State shared between the panel thread and the menu, plus the log file.

use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex};

use fly_lcd7_core::protocol::Brightness;
use fly_lcd7_core::usb::Controls;
use objc2_foundation::NSDate;

pub static STATE: State =
    State { display: AtomicU32::new(0), status: Mutex::new(String::new()), panel: Mutex::new(None) };

pub struct State {
    display: AtomicU32, // 0 = none
    status: Mutex<String>,
    panel: Mutex<Option<(Controls, Brightness)>>,
}

impl State {
    pub fn display(&self) -> Option<u32> {
        Some(self.display.load(Ordering::Relaxed)).filter(|&id| id != 0)
    }

    pub fn status(&self) -> String {
        self.status.lock().unwrap().clone()
    }

    /// Sets the status shown in the menu, and logs it when it changes.
    pub fn set_status(&self, status: impl Into<String>) {
        let status = status.into();
        let mut current = self.status.lock().unwrap();
        if *current != status {
            log(&status);
            *current = status;
        }
    }

    pub fn connected(&self, display: u32, controls: Controls, brightness: Brightness) {
        *self.panel.lock().unwrap() = Some((controls, brightness));
        self.display.store(display, Ordering::Relaxed);
    }

    pub fn disconnected(&self) {
        self.display.store(0, Ordering::Relaxed);
        *self.panel.lock().unwrap() = None;
    }

    pub fn controls(&self) -> Option<Controls> {
        self.panel.lock().unwrap().as_ref().map(|(c, _)| c.clone())
    }

    pub fn brightness(&self) -> Option<Brightness> {
        self.panel.lock().unwrap().as_ref().map(|(_, b)| *b)
    }

    pub fn set_brightness(&self, value: i32) {
        if let Some((_, b)) = self.panel.lock().unwrap().as_mut() {
            b.value = value;
        }
    }
}

static LOG: LazyLock<Option<Mutex<File>>> = LazyLock::new(|| {
    let path = std::env::home_dir()?.join("Library/Logs/fly-lcd7.log");
    File::create(path).ok().map(Mutex::new)
});

/// Writes to standard output and ~/Library/Logs/fly-lcd7.log, which starts fresh on each launch.
pub fn log(message: impl std::fmt::Display) {
    let line = format!("{} {message}", NSDate::now().description());
    println!("{line}");
    if let Some(file) = &*LOG {
        let _ = writeln!(file.lock().unwrap(), "{line}");
    }
}
