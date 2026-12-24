# open-fly-lcd7

This open source driver turns the Mellow FLY-USB-LCD7, a 7-inch 1024x600 USB touchscreen, into an extra monitor.

The project is unofficial. It is not affiliated with or endorsed by Mellow. Use it at your own risk.

| Platform | Status |
| --- | --- |
| macOS | Working. Tested on macOS 27 with Apple silicon and panel firmware v1.0.0-55. |
| Linux | Planned |
| Windows | Planned |

## macOS

You need [Rust](https://rustup.rs) and Xcode's command line tools.

```sh
apps/mac/bundle.sh
open "target/FLY LCD7.app"
```

Allow these in System Settings > Privacy & Security when macOS asks:

- **Screen & System Audio Recording**, to copy the extra monitor's picture to the panel
- **Accessibility**, to turn touches into mouse actions

Use the menu bar icon to change the brightness or quit. Arrange the monitor in System Settings > Displays.

### Touch

| Gesture | Action |
| --- | --- |
| Tap, double-tap | Click, double-click |
| Drag | Left drag |
| Press and hold | Right-click |
| Two-finger tap | Right-click between your fingers |
| Two-finger drag | Scroll, following the "Natural scrolling" setting |

### Keeping permissions between builds

macOS ties permissions to an app's signature, so without a fixed certificate it asks again after every build. To keep them, create a self-signed code signing certificate named `FLY LCD7 Local Signing` in your login keychain. `bundle.sh` uses it if it exists.

### Troubleshooting

- The log is at `~/Library/Logs/fly-lcd7.log`.
- If the panel keeps disconnecting, try another USB port or cable. The panel needs 5 V at 1 A.
- To test the panel without the extra monitor, quit the app and run `target/release/fly-lcd7 --test-pattern`.
- If the screen is too dark to use, quit the app and run `target/release/fly-lcd7 --brightness 80`.

### Known limits

- The extra monitor uses `CGVirtualDisplay`, a private macOS API that could change in any update.
- Pinch to zoom is not supported.

## Layout

| Path | Contents |
| --- | --- |
| `crates/core` | Protocol, USB link and touch gestures shared by every platform |
| `apps/mac` | The macOS app |
| `tools/flyprobe.m` | A standalone protocol test in Objective-C |
| `PROTOCOL.md` | The panel's USB protocol |

Run the tests with `cargo test`. With the panel plugged in and the app closed, `cargo test -- --ignored` also checks brightness control.

## License

[MIT](LICENSE)
