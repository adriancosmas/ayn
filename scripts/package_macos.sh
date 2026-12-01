#!/usr/bin/env bash
# Build Ayn and wrap it as dist/Ayn.app (macOS).
#
#   scripts/package_macos.sh                         this Mac's architecture
#   scripts/package_macos.sh aarch64-apple-darwin    a specific target
#
# The app is ad-hoc signed, not notarized: see BUILD.md.
set -euo pipefail
cd "$(dirname "$0")/.."

target="${1:-}"
version=$(grep -m1 '^version' Cargo.toml | sed -E 's/version = "(.*)"/\1/')

if [ -n "$target" ]; then
  cargo build --release --locked -p ayn-desktop --target "$target"
  bin="target/$target/release/Ayn"
else
  cargo build --release --locked -p ayn-desktop
  bin="target/release/Ayn"
fi

app="dist/Ayn.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/Ayn"
cp crates/ayn-desktop/assets/appicon/Ayn.icns "$app/Contents/Resources/Ayn.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Ayn</string>
  <key>CFBundleDisplayName</key><string>Ayn</string>
  <key>CFBundleIdentifier</key><string>io.github.adriancosmas.ayn</string>
  <key>CFBundleExecutable</key><string>Ayn</string>
  <key>CFBundleIconFile</key><string>Ayn</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST

# Ad-hoc signature: unsigned arm64 binaries do not launch at all.
codesign --force --deep --sign - "$app"
echo "Built $app (version $version)"
