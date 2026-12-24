//! Builds and parses messages for version 6 of the panel's USB protocol. See PROTOCOL.md.

pub const VENDOR_ID: u16 = 0xDEAD;
pub const PRODUCT_ID: u16 = 0x00A0;

const VERSION: u16 = 6;
const CODEC_JPEG: u8 = 0x10;
const FRAME_MAGIC: u32 = 0xA1C6_2B01;
const REGION_MAGIC: u32 = u32::from_le_bytes(*b"jgdr");

pub const FRAME_HEADER_LEN: usize = 20;
pub const REGION_LEN: usize = 16;
pub const CAPS_LEN: usize = 0x10;
pub const REPLY_LEN: usize = 0xB8;
pub const SETTING_LEN: usize = 0x20;
/// Setting type for requests 4 and 5.
pub const BRIGHTNESS: u16 = 1;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Truncated { what: &'static str, len: usize },
    BadMagic(&'static str),
    Version(u16),
    NoJpeg { codecs: u32 },
    Rejected { status: u32 },
    Unsupported(&'static str),
    JpegSize { len: usize, max: usize },
    NotJpeg,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated { what, len } => write!(f, "{what} is too short ({len} bytes)"),
            Self::BadMagic(what) => write!(f, "{what} has the wrong magic"),
            Self::Version(v) => write!(f, "panel speaks protocol version {v}, expected {VERSION}"),
            Self::NoJpeg { codecs } => write!(f, "panel does not support JPEG (codecs {codecs:#x})"),
            Self::Rejected { status } => write!(f, "panel rejected the handshake (status {status})"),
            Self::Unsupported(what) => write!(f, "panel asked for an unsupported {what}"),
            Self::JpegSize { len, max } => write!(f, "JPEG is {len} bytes, the limit is {max}"),
            Self::NotJpeg => write!(f, "frame is not a complete JPEG"),
        }
    }
}

impl std::error::Error for Error {}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn check(b: &[u8], what: &'static str, magic: &[u8; 4], len: usize) -> Result<(), Error> {
    if b.len() < len {
        return Err(Error::Truncated { what, len: b.len() });
    }
    if &b[..4] != magic {
        return Err(Error::BadMagic(what));
    }
    match u16_at(b, 4) {
        VERSION => Ok(()),
        v => Err(Error::Version(v)),
    }
}

fn message<const N: usize>(magic: &[u8; 4]) -> [u8; N] {
    let mut m = [0; N];
    m[..4].copy_from_slice(magic);
    m[4..6].copy_from_slice(&VERSION.to_le_bytes());
    m[6..8].copy_from_slice(&(N as u16).to_le_bytes());
    m
}

/// Checks the reply to request 0 and that the panel can decode JPEG.
pub fn check_caps(b: &[u8]) -> Result<(), Error> {
    check(b, "codec support", b"KXCP", CAPS_LEN)?;
    let codecs = u32_at(b, 8);
    if codecs & 2 == 0 { Err(Error::NoJpeg { codecs }) } else { Ok(()) }
}

/// Request 1: choose JPEG.
pub fn select_jpeg() -> [u8; 0x10] {
    let mut m = message(b"KXSL");
    m[8..12].copy_from_slice(&2u32.to_le_bytes());
    m[12] = CODEC_JPEG;
    m
}

/// The host systems the firmware has names for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows = 1,
    Linux = 2,
    MacOs = 3,
    Android = 4,
}

/// The host details shown on the panel's About page.
#[derive(Debug, Clone, Copy)]
pub struct Host<'a> {
    pub platform: Platform,
    pub version: &'a str,
    pub encoder: &'a str,
}

/// Request 3: send the host details.
pub fn host_info(host: Host) -> [u8; 0xFC] {
    fn put(field: &mut [u8], s: &str) {
        let n = s.floor_char_boundary(field.len() - 1);
        field[..n].copy_from_slice(&s.as_bytes()[..n]);
    }
    let mut m = message(b"KXHI");
    m[8] = host.platform as u8;
    put(&mut m[0x0C..0x6C], host.version);
    put(&mut m[0x6C..0xCC], host.version);
    put(&mut m[0xCC..0xFC], host.encoder);
    m
}

/// Request 5: change the backlight.
pub fn set_brightness(value: i32) -> [u8; 0x18] {
    let mut m = message(b"KXST");
    m[8..10].copy_from_slice(&BRIGHTNESS.to_le_bytes());
    m[12..16].copy_from_slice(&value.to_le_bytes());
    m
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brightness {
    pub value: i32,
    pub min: i32,
    pub max: i32,
    /// The vendor app treats 1 as settled and 3 as still changing. Other values are unknown.
    pub state: u16,
    pub second: i32,
}

impl Brightness {
    /// Parses the reply to request 4.
    pub fn parse(b: &[u8]) -> Result<Self, Error> {
        check(b, "brightness", b"KXST", SETTING_LEN)?;
        let at = |i| u32_at(b, i).cast_signed();
        let this = Self { value: at(0x10), min: at(0x18), max: at(0x1C), state: u16_at(b, 0x0A), second: at(0x14) };
        if this.min < this.max { Ok(this) } else { Err(Error::Unsupported("brightness range")) }
    }
}

/// The panel parameters from the handshake reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panel {
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub quality: u8,
    pub max_jpeg: usize,
}

impl Panel {
    /// Parses the reply to request 2.
    pub fn parse(b: &[u8]) -> Result<Self, Error> {
        check(b, "handshake reply", b"KXHR", REPLY_LEN)?;
        match u32_at(b, 8) {
            1 => {}
            status => return Err(Error::Rejected { status }),
        }
        let p = &b[0x18..];
        if p[4] != CODEC_JPEG {
            return Err(Error::Unsupported("codec"));
        }
        if !(1..=100).contains(&p[5]) {
            return Err(Error::Unsupported("JPEG quality"));
        }
        if p[6] != 0 || p[7] != 0 {
            return Err(Error::Unsupported("pixel format"));
        }
        let panel = Self {
            width: u16_at(p, 0x0A),
            height: u16_at(p, 0x0C),
            fps: match u16_at(p, 0x0E) {
                0 => 60,
                fps => fps,
            },
            quality: p[5],
            max_jpeg: u32_at(p, 0x91) as usize,
        };
        if panel.width == 0 || panel.height == 0 {
            return Err(Error::Unsupported("screen size"));
        }
        Ok(panel)
    }

    /// Wraps a full-screen JPEG for the panel. The panel drops malformed frames without a USB
    /// error, so this returns an error for them.
    pub fn frame(&self, seq: u16, jpeg: &[u8]) -> Result<Frame, Error> {
        if !jpeg.starts_with(&[0xFF, 0xD8]) || !jpeg.ends_with(&[0xFF, 0xD9]) {
            return Err(Error::NotJpeg);
        }
        if jpeg.len() > self.max_jpeg {
            return Err(Error::JpegSize { len: jpeg.len(), max: self.max_jpeg });
        }
        let len = (REGION_LEN + jpeg.len()) as u32;

        let mut payload = Vec::with_capacity(len as usize);
        payload.extend(REGION_MAGIC.to_le_bytes());
        payload.extend(len.to_le_bytes());
        for v in [0, 0, self.width, self.height] {
            payload.extend(v.to_le_bytes());
        }
        payload.extend(jpeg);

        let mut header = [0; FRAME_HEADER_LEN];
        header[0..4].copy_from_slice(&FRAME_MAGIC.to_le_bytes());
        header[4..8].copy_from_slice(&len.to_le_bytes());
        header[8..10].copy_from_slice(&seq.to_le_bytes());
        header[10] = CODEC_JPEG;
        header[11] = self.quality;
        header[14..16].copy_from_slice(&crc16(&payload).to_le_bytes());
        header[16..20].copy_from_slice(&FRAME_MAGIC.to_le_bytes());
        Ok(Frame { header, payload })
    }
}

/// One frame, ready to send as two bulk writes.
pub struct Frame {
    pub header: [u8; FRAME_HEADER_LEN],
    pub payload: Vec<u8>,
}

const CRC_TABLE: [u16; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = (i as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            c = if c & 0x8000 != 0 { (c << 1) ^ 0x1021 } else { c << 1 };
            bit += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

/// CRC-16/CCITT-FALSE.
fn crc16(data: &[u8]) -> u16 {
    data.iter().fold(0xFFFF, |c, &b| (c << 8) ^ CRC_TABLE[usize::from((c >> 8) as u8 ^ b)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply() -> [u8; REPLY_LEN] {
        let mut b = message(b"KXHR");
        b[8] = 1;
        let p = &mut b[0x18..];
        p[4] = CODEC_JPEG;
        p[5] = 90;
        p[0x0A..0x0C].copy_from_slice(&1024u16.to_le_bytes());
        p[0x0C..0x0E].copy_from_slice(&600u16.to_le_bytes());
        p[0x91..0x95].copy_from_slice(&524_288u32.to_le_bytes());
        b
    }

    #[test]
    fn crc_matches_the_standard_check_value() {
        assert_eq!(crc16(b"123456789"), 0x29B1);
    }

    #[test]
    fn parses_the_panel_and_defaults_fps() {
        let p = Panel::parse(&reply()).unwrap();
        assert_eq!(p, Panel { width: 1024, height: 600, fps: 60, quality: 90, max_jpeg: 524_288 });
    }

    #[test]
    fn rejects_bad_replies() {
        assert_eq!(Panel::parse(&reply()[..20]), Err(Error::Truncated { what: "handshake reply", len: 20 }));
        let mut b = reply();
        b[8] = 2;
        assert_eq!(Panel::parse(&b), Err(Error::Rejected { status: 2 }));
        let mut b = reply();
        b[4] = 5;
        assert_eq!(Panel::parse(&b), Err(Error::Version(5)));
    }

    #[test]
    fn frame_has_region_header_and_covers_it_with_length_and_crc() {
        let p = Panel::parse(&reply()).unwrap();
        let f = p.frame(7, &[0xFF, 0xD8, 1, 2, 0xFF, 0xD9]).unwrap();
        assert_eq!(f.payload[..4], *b"jgdr");
        assert_eq!(u32_at(&f.payload, 4), 22);
        assert_eq!([8, 10, 12, 14].map(|at| u16_at(&f.payload, at)), [0, 0, 1024, 600]);
        assert_eq!(u32_at(&f.header, 4), 22);
        assert_eq!(u16_at(&f.header, 8), 7);
        assert_eq!(f.header[10..14], [0x10, 90, 0, 0]);
        assert_eq!(u16_at(&f.header, 14), crc16(&f.payload));
    }

    #[test]
    fn refuses_frames_the_panel_would_drop() {
        let p = Panel::parse(&reply()).unwrap();
        assert_eq!(p.frame(1, &[0xFF, 0xD8, 0]).err(), Some(Error::NotJpeg));
        let mut big = vec![0; p.max_jpeg + 1];
        big[..2].copy_from_slice(&[0xFF, 0xD8]);
        let n = big.len();
        big[n - 2..].copy_from_slice(&[0xFF, 0xD9]);
        assert!(matches!(p.frame(1, &big), Err(Error::JpegSize { .. })));
    }

    #[test]
    fn brightness_round_trip() {
        let m = set_brightness(60);
        assert_eq!((u16_at(&m, 6), u16_at(&m, 8), u32_at(&m, 12)), (0x18, 1, 60));
        let mut b: [u8; SETTING_LEN] = message(b"KXST");
        b[0x10] = 80;
        b[0x1C] = 100;
        assert_eq!(Brightness::parse(&b), Ok(Brightness { value: 80, min: 0, max: 100, state: 0, second: 0 }));
    }

    #[test]
    fn host_info_truncates_long_strings_with_a_terminator() {
        let m = host_info(Host { platform: Platform::MacOs, version: "1.0", encoder: &"x".repeat(100) });
        assert_eq!(m[8], 3);
        assert_eq!(m[0xFB], 0);
        assert_eq!(m[0xFA], b'x');
    }
}
