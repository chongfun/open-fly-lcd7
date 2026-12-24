//! Turns the Mellow FLY-USB-LCD7 into an extra Mac monitor.

mod capture;
mod encoder;
mod menu;
mod state;
mod test_pattern;
mod touch_input;
mod virtual_display;

use std::thread::sleep;
use std::time::{Duration, Instant};

use fly_lcd7_core::protocol::{Host, Platform};
use fly_lcd7_core::usb::{Error, Link};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use objc2_core_graphics::CGDisplayIsAsleep;

use capture::Capture;
use encoder::Encoder;
use menu::MenuBar;
use state::{STATE, log};
use virtual_display::{Spec, VirtualDisplay};

const HOST: Host = Host {
    platform: Platform::MacOs,
    version: concat!("fly-lcd7 ", env!("CARGO_PKG_VERSION")),
    encoder: "JPEG / VideoToolbox",
};

/// How often to resend the last frame while the picture is still. macOS does not send new frames
/// then, and the panel turns its backlight off after about 30 seconds without video.
const REPEAT: Duration = Duration::from_secs(10);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--test-pattern"] => Some(test_pattern(Duration::from_secs(20))),
        ["--brightness", value] => Some(set_brightness(value)),
        _ => None,
    };
    if let Some(result) = command {
        if let Err(e) = result {
            eprintln!("failed: {e}");
            std::process::exit(1);
        }
        return;
    }
    let mtm = MainThreadMarker::new().expect("main runs on the main thread");
    let _menu = MenuBar::new(mtm);
    touch_input::start();
    std::thread::spawn(|| {
        wait_for_permission();
        log(touch_input::access_report());
        if !touch_input::has_permission() {
            touch_input::request_permission();
            std::thread::spawn(|| {
                while !touch_input::has_permission() {
                    sleep(Duration::from_secs(1));
                }
                log(touch_input::access_report());
            });
        }
        serve();
    });
    NSApplication::sharedApplication(mtm).run();
}

fn wait_for_permission() {
    if !capture::request_permission() {
        STATE.set_status("Waiting for Screen Recording permission");
        while !capture::has_permission() {
            sleep(Duration::from_secs(2));
        }
    }
}

/// Runs the panel whenever it is plugged in. Does not return.
fn serve() {
    loop {
        match Link::open(HOST) {
            Ok(None) => STATE.set_status("Panel not connected"),
            Ok(Some(link)) => {
                log(format!("found {:?}", link.panel));
                let result = run(link);
                STATE.disconnected();
                if let Err(e) = result {
                    STATE.set_status(format!("Panel stopped: {e}"));
                }
            }
            Err(e) => STATE.set_status(format!("Cannot connect to the panel: {e}")),
        }
        sleep(Duration::from_secs(1));
    }
}

fn run(mut link: Link) -> Result<(), Error> {
    let panel = link.panel.clone();
    let mut encoder = Encoder::new(panel.width, panel.height, panel.quality, panel.max_jpeg)?;
    let display = VirtualDisplay::new(&Spec {
        name: "FLY-LCD7",
        width: panel.width.into(),
        height: panel.height.into(),
        fps: panel.fps.into(),
        size_mm: (154.0, 86.0),
        vendor: 0x2C04, // "KHD", from the panel's EDID
        product: 0x1307,
        serial: 1,
    })?;
    let capture = Capture::start(display.id(), panel.width, panel.height, panel.fps)?;
    let controls = link.controls();
    STATE.connected(display.id(), controls.clone(), controls.brightness()?);
    STATE.set_status("Connected");

    let mut last_jpeg = Vec::new();
    let mut last_sent = Instant::now();
    let mut stats = Stats::new();
    loop {
        match capture.next(Duration::from_secs(1))? {
            Some(image) => {
                last_jpeg = encoder.encode(&image)?;
                link.send(&last_jpeg)?;
                last_sent = Instant::now();
                stats.frame(last_jpeg.len());
            }
            None => {
                STATE.set_brightness(controls.brightness()?.value); // fails if the panel is unplugged
                let asleep = CGDisplayIsAsleep(display.id());
                if !asleep && !last_jpeg.is_empty() && last_sent.elapsed() >= REPEAT {
                    link.send(&last_jpeg)?;
                    last_sent = Instant::now();
                }
            }
        }
    }
}

/// Sets the brightness from the command line. Quit the app first.
fn set_brightness(value: &str) -> Result<(), Error> {
    let value = value.parse::<i32>()?.clamp(1, 100);
    let link = Link::open(HOST)?.ok_or("the panel is not plugged in")?;
    let controls = link.controls();
    println!("before: {:?}", controls.brightness()?);
    controls.set_brightness(value)?;
    for _ in 0..4 {
        sleep(Duration::from_millis(250));
        println!("after: {:?}", controls.brightness()?);
    }
    Ok(())
}

fn test_pattern(length: Duration) -> Result<(), Error> {
    let mut link = Link::open(HOST)?.ok_or("the panel is not plugged in")?;
    let panel = link.panel.clone();
    println!("panel connected: {panel:?}");
    let mut encoder = Encoder::new(panel.width, panel.height, panel.quality, panel.max_jpeg)?;
    let start = Instant::now();
    let interval = Duration::from_secs(1) / u32::from(panel.fps);
    let mut frames = 0;
    while start.elapsed() < length {
        let image = test_pattern::draw(panel.width, panel.height, frames)?;
        link.send(&encoder.encode(&image)?)?;
        frames += 1;
        sleep((interval * frames as u32).saturating_sub(start.elapsed()));
    }
    println!("sent {frames} frames, {:.1} fps", frames as f64 / start.elapsed().as_secs_f64());
    Ok(())
}

/// Logs throughput every 10 seconds while the picture is changing.
struct Stats {
    since: Instant,
    frames: u32,
    bytes: usize,
}

impl Stats {
    fn new() -> Self {
        Self { since: Instant::now(), frames: 0, bytes: 0 }
    }

    fn frame(&mut self, len: usize) {
        self.frames += 1;
        self.bytes += len;
        let secs = self.since.elapsed().as_secs_f64();
        if secs >= 10.0 {
            let size = self.bytes / self.frames as usize / 1024;
            log(format!("{:.1} fps, {size} KB per frame", f64::from(self.frames) / secs));
            *self = Self::new();
        }
    }
}
