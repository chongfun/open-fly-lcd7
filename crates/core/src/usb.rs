//! The USB link to the panel: handshake, frames and brightness.

use std::time::Duration;

use nusb::transfer::{Buffer, Bulk, ControlIn, ControlOut, ControlType, Out, Recipient};
use nusb::{Endpoint, Interface, MaybeFuture};

use crate::protocol::{self, BRIGHTNESS, Brightness, Host, Panel};

pub type Error = Box<dyn std::error::Error + Send + Sync>;

const TIMEOUT: Duration = Duration::from_secs(2);
const CHUNK: usize = 256 * 1024;

pub struct Link {
    interface: Interface,
    out: Endpoint<Bulk, Out>,
    pub panel: Panel,
    seq: u16,
}

impl Link {
    /// Connects to the panel, or returns `None` if it is not plugged in.
    pub fn open(host: Host) -> Result<Option<Self>, Error> {
        let found = nusb::list_devices()
            .wait()?
            .find(|d| d.vendor_id() == protocol::VENDOR_ID && d.product_id() == protocol::PRODUCT_ID);
        let Some(info) = found else { return Ok(None) };
        let interface = info.open().wait()?.claim_interface(0).wait()?;

        protocol::check_caps(&read(&interface, 0, 0, protocol::CAPS_LEN)?)?;
        write(&interface, 1, 0, &protocol::select_jpeg())?;
        write(&interface, 3, 0, &protocol::host_info(host))?;
        let panel = Panel::parse(&read(&interface, 2, 0, protocol::REPLY_LEN)?)?;

        let out = interface.endpoint::<Bulk, Out>(0x01)?;
        Ok(Some(Self { interface, out, panel, seq: 0 }))
    }

    pub fn send(&mut self, jpeg: &[u8]) -> Result<(), Error> {
        self.seq = self.seq.wrapping_add(1);
        let frame = self.panel.frame(self.seq, jpeg)?;
        self.bulk(frame.header.to_vec())?;
        for chunk in frame.payload.chunks(CHUNK) {
            self.bulk(chunk.to_vec())?;
        }
        Ok(())
    }

    pub fn controls(&self) -> Controls {
        Controls(self.interface.clone())
    }

    fn bulk(&mut self, data: Vec<u8>) -> Result<(), Error> {
        let len = data.len();
        let done = self.out.transfer_blocking(Buffer::from(data), TIMEOUT);
        done.status?;
        if done.actual_len == len { Ok(()) } else { Err("short USB write".into()) }
    }
}

/// Reads and changes the brightness. Any thread can use this while another sends frames.
#[derive(Clone)]
pub struct Controls(Interface);

impl Controls {
    /// Reads the backlight brightness. It fails once the panel is unplugged, so callers also use it
    /// to detect that.
    pub fn brightness(&self) -> Result<Brightness, Error> {
        Ok(Brightness::parse(&read(&self.0, 4, BRIGHTNESS, protocol::SETTING_LEN)?)?)
    }

    pub fn set_brightness(&self, value: i32) -> Result<(), Error> {
        write(&self.0, 5, BRIGHTNESS, &protocol::set_brightness(value))
    }
}

fn read(interface: &Interface, request: u8, value: u16, len: usize) -> Result<Vec<u8>, Error> {
    let setup = ControlIn {
        control_type: ControlType::Vendor,
        recipient: Recipient::Interface,
        request,
        value,
        index: 0,
        length: len as u16,
    };
    Ok(interface.control_in(setup, TIMEOUT).wait()?)
}

fn write(interface: &Interface, request: u8, value: u16, data: &[u8]) -> Result<(), Error> {
    let setup = ControlOut {
        control_type: ControlType::Vendor,
        recipient: Recipient::Interface,
        request,
        value,
        index: 0,
        data,
    };
    Ok(interface.control_out(setup, TIMEOUT).wait()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the panel connected and the app closed. Run with:
    /// cargo test -p fly-lcd7-core -- --ignored
    #[test]
    #[ignore]
    fn brightness_can_be_changed() {
        let host = Host { platform: protocol::Platform::MacOs, version: "test", encoder: "test" };
        let link = Link::open(host).unwrap().expect("panel not plugged in");
        let controls = link.controls();
        let before = controls.brightness().unwrap();
        let target = if before.value > 50 { 30 } else { 90 };
        controls.set_brightness(target).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let during = controls.brightness().unwrap();
        controls.set_brightness(before.value).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let after = controls.brightness().unwrap();
        println!("before {before:?}, during {during:?}, after {after:?}");
        assert_eq!((during.value, after.value), (target, before.value));
    }
}
