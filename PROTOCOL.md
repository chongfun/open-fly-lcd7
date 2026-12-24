# FLY-USB-LCD7 USB protocol (version 6)

Recovered from the arm64 binary in `FlyUsbDisplay-Driver.pkg` 1.0.76 (SHA-256 `d6fd29b5...f36412`) and the panel's public firmware `v1.0.0-65-g8b5d0eb` (`ota.cpio`, SHA-256 `4c5ab8fb...b18331`), which was disassembled but not flashed.

The tested panel runs older firmware, `v1.0.0-55-gd29e6a2` (built Sep 22 2026). Firmware details marked [RE] come from build 65 and may differ slightly on build 55. The vendor's Windows driver `v1.0.0-67-g787f2c4` also uses JPEG with this panel, encoded on the CPU with libjpeg-turbo.

Each detail is marked with how it was checked:

- [HW] is confirmed on a real panel with `tools/flyprobe.m` or the Rust app
- [RE] is read from the disassembly and not tested on hardware

The panel accepts bad frames without a USB error and then drops them. To confirm that it showed a frame, check the screen or the panel's FPS overlay.

## Origin

The panel runs a customized ArtInChip AiCast firmware. The frame magic, 20-byte header, and parameter block match stock AiCast (version 5), as documented by [lightning-z-screen](https://github.com/toxifly/lightning-z-screen) and [artinchip-linux](https://github.com/hevnsnt/artinchip-linux). Stock AiCast also requires an RSA exchange over EP1 before frames. The FLY app has no such step and uses the `KX` handshake below instead.

The [vendor docs](https://mellow.klipper.cn/en/docs/ProductDoc/Screen/fly-usb-lcd7/connection) say the backlight turns off after about 30 seconds without video and wakes when video returns. Holding both bottom corners for 3 seconds opens a settings panel with a live FPS overlay and host driver status.

## Device [HW]

VID:PID `DEAD:00A0`, "KX USB Display" by MELLOW, USB 2.0 high speed, composite.

| Interface | Class | Use | Endpoints |
| --- | --- | --- | --- |
| 0 | Vendor (FF) | Video | EP1 OUT bulk, EP1 IN bulk (the vendor app does not use IN) |
| 1 | HID | 5-point touch digitizer | EP2 IN interrupt |
| 2, 3 | Audio (UAC2) | Speaker, handled by macOS | EP3 OUT, EP4 IN isochronous |
| 4 | Mass storage | Handled by macOS | EP2 OUT, EP3 IN bulk |

Only interface 0 needs a custom driver. macOS does not attach one, so a normal user process can claim the interface without a kext, a DriverKit extension or root.

## Control requests

Vendor requests to interface 0: `bmRequestType` is `0x41` out and `0xC1` in, `wIndex` = 0. All integers are little-endian and structs are packed.
Every struct starts with an 8-byte header: 4-byte ASCII magic, `u16 version` = 6, `u16 size` (whole struct).

| bRequest | Direction | wValue | Magic | Size | Purpose | Status |
| --- | --- | --- | --- | --- | --- | --- |
| 0 | IN | 0 | `KXCP` | 0x10 | Read codec support | [HW] |
| 1 | OUT | 0 | `KXSL` | 0x10 | Select codec | [HW] |
| 3 | OUT | 0 | `KXHI` | 0xFC | Host info strings | [HW] |
| 2 | IN | 0 | `KXHR` | 0xB8 | Handshake result and panel parameters | [HW] |
| 4 | IN | setting type | `KXST` | 0x20 | Read a setting | [HW] |
| 5 | OUT | setting type | `KXST` | 0x18 | Write a setting | [HW] |

Handshake order: 0, 1, 3, 2. Request 4 stalled when sent before the handshake [HW].

### Codecs

| Codec | ID | Support bit | Payload |
| --- | --- | --- | --- |
| Raw RGB | 0x00 | 1 | [RE] |
| JPEG | 0x10 | 2 | Region header plus one JPEG [HW] |
| H.264 | 0x11 | 4 | Annex B, Baseline, no reordering, SPS/PPS before each keyframe [RE] |
| QOI | 0x12 | 8 | `quality` 0 = QOI, 1 = a QOIF2/RGB565 variant [RE] |

The tested panel reports `0x2`, which is JPEG only. The vendor app prefers H.264, then JPEG, QOI, RGB.

### Structs (offsets from the start of the struct)

`KXCP`: `u32 deviceCodecs` @08, `u32` zero @0C.

`KXSL`: `u32 hostCodecs` @08 (vendor sends 0xF), `u8 codec` @0C, 3 zero bytes.

`KXHI`: `u8` platform @08 (1 Windows, 2 Linux, 3 macOS, 4 Android), 3 zero bytes, `char[96]` @0C and `char[96]` @6C (vendor sends its version in both), `char[48]` encoder name @CC. Other strings cause no USB error, but whether the firmware checks them is unknown. The vendor app resends this if its encoder changes.

`KXHR`: `u32 status` @08 (1 = ok), `u32 deviceCodecs` @0C, `u32 hostCodecs` @10, `u8 codec` @14, 3 zero bytes, then parameters @18:

| Offset in parameters | Type | Field | Tested panel |
| --- | --- | --- | --- |
| 00 | u16 | Version | 6 |
| 02 | u16 | Chip ID (ArtInChip D133) | 0xD133 |
| 04 | u8 | Codec | 0x10 |
| 05 | u8 | JPEG quality 1-100 | 90 |
| 06 | u8 | Pixel format | 0 |
| 07 | u8 | LZ4 payload flag | 0 |
| 08 | u16 | Mode count | 1 |
| 0A | u16 | Width | 1024 |
| 0C | u16 | Height | 600 |
| 0E | u16 | Frame rate (0 means 60) | 60 |
| 10 | 128 bytes | EDID | "FLY-LCD7", 154 x 86 mm, valid checksum |
| 90 | u8 | Unknown, vendor app requires 1 or 3 | 1 |
| 91 | u32 | Max JPEG bytes | 524288 |
| 95 | 11 bytes | Zero | |

`KXST` read: `u16 type` @08, `u16 state` @0A, `u32` unknown @0C, `i32` value @10, `i32` second value @14 (current/target or saved, not determined), `i32 min` @18, `i32 max` @1C.

`KXST` write: `u16 type` @08, `i32 value` @0C, 8 zero bytes. The vendor app then polls request 4 every 2 ms, up to 25 times, until `state` is 1 and the value @10 matches.

Setting type 1 is backlight brightness, 0-100. It is the only type the vendor app uses.

## Video frames [HW]

Each frame is two writes to EP1 OUT: a 20-byte header, then the payload in chunks of up to 256 KiB. The vendor app sends no extra zero-length packet.

| Offset | Type | Field |
| --- | --- | --- |
| 00 | u32 | Magic `0xA1C62B01` |
| 04 | u32 | Payload length |
| 08 | u16 | Sequence, first frame is 1, wraps |
| 0A | 4 bytes | Codec, quality, pixel format, LZ4 flag, copied from parameters 04-07 |
| 0E | u16 | CRC-16/CCITT-FALSE of the payload (poly 0x1021, init 0xFFFF) |
| 10 | u32 | Magic again (the firmware also accepts `0xA1C62B04` here [RE]) |

A JPEG payload starts with a 16-byte region header. The payload length and CRC cover both the region header and the JPEG.

| Offset in payload | Type | Field |
| --- | --- | --- |
| 00 | u32 | Magic `0x7264676A`, bytes `jgdr` |
| 04 | u32 | Payload length, including these 16 bytes |
| 08 | u16 | X |
| 0A | u16 | Y |
| 0C | u16 | Width |
| 0E | u16 | Height |
| 10 | bytes | JPEG, starting `FF D8` and ending `FF D9` |

The vendor app always sends the full screen: 0, 0, 1024, 600. The firmware also accepts smaller regions, but after a rejected frame it ignores them until a full frame arrives [RE].

The firmware drops a frame if the region is missing, empty, or off screen, if the CRC is wrong, if the codec is not 0x10, if quality is outside 1-100, if pixel format or LZ4 is not 0, or if the JPEG start or end marker is missing [RE].

If the LZ4 flag is set, the payload is `u32 uncompressedLength` plus one LZ4 block with a 16 KiB match window, and the length and CRC cover the compressed form [RE].

If a JPEG is over the size limit, the vendor app lowers the quality in steps of 10 and re-encodes it. If it is still too big at quality 20, the app drops the frame [RE].

## Touch [RE, plus the live HID descriptor]

Report ID 1, 44 bytes including the ID. After the ID: five 8-byte contacts, `u16` scan time @40, `u8` contact count @42.

Contact: bit 0 of byte 0 = touching, `u8` contact ID @1, `u16` X @2 (0-1023), `u16` Y @4 (0-599), `u8` width @6, `u8` height @7.

The vendor app uses only the first active contact and posts left mouse down, drag, and up events.

## How the vendor app works [RE]

1. libusb hotplug waits for the panel, then does the handshake.
2. Private `CGVirtualDisplay` API creates a monitor at the panel's size, HiDPI off.
3. ScreenCaptureKit captures it as BGRA with the cursor (queue depth 3), with `CGDisplayStream` as fallback.
4. A one-slot queue keeps only the newest frame, so a slow encode drops frames instead of adding lag.
5. VideoToolbox encodes hardware JPEG, with ImageIO as fallback.
6. IOHIDManager reads touches and CGEvent posts them.

The app needs Screen Recording permission for video and Accessibility permission for touch.

## Open questions

- Why the panel re-enumerated several times on one USB port, once about 90 seconds into a stream
- The unknown fields above
- Whether a static screen counts as "no video". ScreenCaptureKit sends nothing while the screen is static, so a driver may need to resend the last frame to stop the backlight turning off.
- What EP1 IN is for. It returned nothing during a 4 second stream.
