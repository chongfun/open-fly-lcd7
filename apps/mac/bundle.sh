#!/bin/sh
# Builds "target/FLY LCD7.app". macOS gives an app bundle its own Screen Recording permission.
set -eu
cd "$(dirname "$0")/../.."
cargo build --release -p fly-lcd7-mac
app="target/FLY LCD7.app"
mkdir -p "$app/Contents/MacOS"
cp target/release/fly-lcd7 "$app/Contents/MacOS/fly-lcd7"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.fly-lcd7</string>
<key>CFBundleName</key><string>FLY LCD7</string>
<key>CFBundleExecutable</key><string>fly-lcd7</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST
# A fixed certificate lets macOS remember the app's permissions between builds.
identity="FLY LCD7 Local Signing"
if ! security find-certificate -c "$identity" >/dev/null 2>&1; then
    echo "no \"$identity\" certificate, so macOS will ask for permissions again after each build"
    identity=-
fi
codesign --force --sign "$identity" "$app"
echo "built $app"
