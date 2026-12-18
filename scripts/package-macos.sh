#!/usr/bin/env bash
# Build Otoro.app (and optionally a .dmg): one Rust binary with the web UI embedded.
#
# Usage:
#   scripts/package-macos.sh [--dmg] [--skip-web] [--universal]
#
# Distribution signing (optional, via environment):
#   OTORO_SIGN_IDENTITY   codesign identity, e.g. "Developer ID Application: Name (TEAMID)".
#                         Signs with the hardened runtime and a secure timestamp.
#                         Without it the bundle is ad-hoc signed (local use only).
#   OTORO_NOTARY_PROFILE  notarytool keychain profile (xcrun notarytool store-credentials).
#                         With --dmg, submits the .dmg for notarization and staples the ticket.
#
# Output:
#   dist-desktop/Otoro.app
#   dist-desktop/Otoro-<version>-<arch>.dmg   (with --dmg)
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "This packaging script targets macOS." >&2
  exit 1
fi

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

make_dmg=0 skip_web=0 universal=0
for arg in "$@"; do
  case "$arg" in
    --dmg) make_dmg=1 ;;
    --skip-web) skip_web=1 ;;
    --universal) universal=1 ;;
    *) echo "Unknown option: $arg" >&2; exit 1 ;;
  esac
done

sign_identity="${OTORO_SIGN_IDENTITY:-}"
notary_profile="${OTORO_NOTARY_PROFILE:-}"
if [[ -n "$notary_profile" && -z "$sign_identity" ]]; then
  echo "OTORO_NOTARY_PROFILE requires OTORO_SIGN_IDENTITY (notarization needs a Developer ID signature)." >&2
  exit 1
fi

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
host_arch="$(uname -m)"

# rustup's default toolchain may be an old or foreign-arch one; prefer a native stable.
cargo=(cargo)
if [[ -z "${RUSTUP_TOOLCHAIN:-}" ]] && command -v rustup >/dev/null; then
  native="stable-$([[ "$host_arch" == arm64 ]] && echo aarch64 || echo x86_64)-apple-darwin"
  if rustup toolchain list | grep -q "^$native"; then cargo=(rustup run "$native" cargo); fi
fi

run() { echo "→ $*"; "$@"; }

# 1. Web UI (embedded into the binary at compile time)
if [[ $skip_web -eq 0 ]]; then
  [[ -d node_modules ]] || run npm ci
  run npm run build
fi
[[ -f dist/web/index.html ]] || { echo "dist/web is missing: run npm run build" >&2; exit 1; }

# 2. Release binary
if [[ $universal -eq 1 ]]; then
  arch_label=universal
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    run "${cargo[@]}" build --release -p otoro --features desktop --target "$t"
  done
  bin="$root/target/otoro-universal"
  run lipo -create -output "$bin" target/aarch64-apple-darwin/release/otoro target/x86_64-apple-darwin/release/otoro
else
  arch_label="$([[ "$host_arch" == arm64 ]] && echo arm64 || echo x64)"
  run "${cargo[@]}" build --release -p otoro --features desktop
  bin="$root/target/release/otoro"
fi

# 3. Otoro.app
out="$root/dist-desktop"
app="$out/Otoro.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/otoro"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>ja</string>
  <key>CFBundleDisplayName</key>
  <string>Otoro</string>
  <key>CFBundleExecutable</key>
  <string>otoro</string>
  <key>CFBundleIconFile</key>
  <string>Otoro</string>
  <key>CFBundleIdentifier</key>
  <string>io.github.karamage.otoro</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Otoro</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$version</string>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSRequiresAquaSystemAppearance</key>
  <false/>
</dict>
</plist>
PLIST

# Icon: docs/images/icon-512.png → Otoro.icns
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
iconset="$work/Otoro.iconset"
mkdir -p "$iconset"
src_png="$root/docs/images/icon-512.png"
for spec in 16:icon_16x16 32:icon_16x16@2x 32:icon_32x32 64:icon_32x32@2x 128:icon_128x128 \
            256:icon_128x128@2x 256:icon_256x256 512:icon_256x256@2x 512:icon_512x512 1024:icon_512x512@2x; do
  sips -z "${spec%%:*}" "${spec%%:*}" "$src_png" --out "$iconset/${spec#*:}.png" >/dev/null
done
run iconutil -c icns "$iconset" -o "$app/Contents/Resources/Otoro.icns"

# 4. Code signing
if [[ -n "$sign_identity" ]]; then
  run codesign --force --options runtime --timestamp --sign "$sign_identity" "$app"
  run codesign --verify --deep --strict --verbose=2 "$app"
else
  # Ad-hoc signature so macOS runs the bundle locally.
  run codesign --force --sign - "$app"
fi

# 5. Optional DMG
dmg=""
if [[ $make_dmg -eq 1 ]]; then
  dmg="$out/Otoro-$version-$arch_label.dmg"
  rm -f "$dmg"
  stage="$work/dmg"
  mkdir -p "$stage"
  cp -R "$app" "$stage/Otoro.app"
  ln -s /Applications "$stage/Applications"
  run hdiutil create -volname Otoro -srcfolder "$stage" -ov -format ULMO "$dmg"
  if [[ -n "$sign_identity" ]]; then
    run codesign --force --timestamp --sign "$sign_identity" "$dmg"
  fi
  if [[ -n "$notary_profile" ]]; then
    run xcrun notarytool submit "$dmg" --keychain-profile "$notary_profile" --wait
    run xcrun stapler staple "$dmg"
    run xcrun stapler validate "$dmg"
    run spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
  fi
fi

echo
echo "✓ Built $app ($(du -sh "$app" | cut -f1))"
[[ -n "$dmg" ]] && echo "✓ Built $dmg ($(du -sh "$dmg" | cut -f1))"
exit 0
