//! The Mellow FLY-USB-LCD7 code that every platform shares.
//!
//! Each app supplies the extra monitor, its pictures as JPEGs and, on macOS, the mouse events.

pub mod protocol;
pub mod touch;
pub mod usb;
