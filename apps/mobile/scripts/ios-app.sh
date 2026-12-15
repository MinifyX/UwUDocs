#!/usr/bin/env bash
# The mobile app as an iOS app, without an Xcode project: cargo builds the program, this script
# puts the bundle together (like UwUMail's apps/native/scripts/ios-app.sh).
#
#   apps/mobile/scripts/ios-app.sh simulator|device [out-dir]
#
# simulator: "<out>/UwUDocs.app", ad-hoc signed, for `xcrun simctl install`.
# device:    signed for development with the first "Apple Development" identity and the profile
#            in UWUDOCS_PROFILE (app.uwudocs), for `xcrun devicectl device install app`.
set -euo pipefail
# A Cargo workspace of its own (apps/mobile).
cd "$(dirname "$0")/.."
what="${1:?simulator or device}"
case "$what" in
simulator) triple=aarch64-apple-ios-sim platform=iPhoneSimulator sdk=iphonesimulator ;;
device) triple=aarch64-apple-ios platform=iPhoneOS sdk=iphoneos ;;
*) echo "simulator or device" >&2; exit 2 ;;
esac
target_dir="${CARGO_TARGET_DIR:-target}"
out="${2:-$target_dir/ios-app/$what}"
id="app.uwudocs"
min_os=17.0
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)"

export IPHONEOS_DEPLOYMENT_TARGET=$min_os
cargo build --locked --bin uwudocs-mobile --release --target "$triple"

app="$out/UwUDocs.app"
rm -rf "$app"
mkdir -p "$app"
cp "$target_dir/$triple/release/uwudocs-mobile" "$app/UwUDocs"
# The icon without an asset catalog: Info.plist names the files (CFBundleIconFiles).
cp ios/AppIcon60x60@2x.png ios/AppIcon60x60@3x.png "$app/"

# The Info.plist: what the app declares, its version, and what Xcode would add about the SDK.
info="$app/Info.plist"
cp ios/Info.plist "$info"
pb() { /usr/libexec/PlistBuddy -c "$1" "$info" >/dev/null; }
pb "Set :CFBundleShortVersionString ${version%%-*}"
pb "Set :CFBundleVersion ${UWUDOCS_BUILD:-1}"
pb "Set :MinimumOSVersion $min_os"
pb "Add :CFBundleSupportedPlatforms array"
pb "Add :CFBundleSupportedPlatforms:0 string $platform"
sdk_version="$(xcrun --sdk "$sdk" --show-sdk-version)"
sdk_build="$(xcrun --sdk "$sdk" --show-sdk-build-version)"
pb "Add :DTPlatformName string $sdk"
pb "Add :DTPlatformVersion string $sdk_version"
pb "Add :DTPlatformBuild string $sdk_build"
pb "Add :DTSDKName string $sdk$sdk_version"
pb "Add :DTSDKBuild string $sdk_build"
pb "Add :DTXcode string $(xcodebuild -version | sed -n 's/^Xcode \([0-9]*\)\.\([0-9]*\).*/\1\20/p')"
pb "Add :DTXcodeBuild string $(xcodebuild -version | sed -n 's/^Build version //p')"
pb "Add :DTCompiler string com.apple.compilers.llvm.clang.1_0"
pb "Add :BuildMachineOSBuild string $(sw_vers -buildVersion)"
plutil -lint "$info" >/dev/null

case "$what" in
simulator)
  codesign --force --sign - --timestamp=none "$app"
  ;;
device)
  identity="$(security find-identity -v -p codesigning | awk -F'"' '/Apple Development/ { print $2; exit }')"
  test -n "$identity" || { echo "No Apple Development identity in the keychain" >&2; exit 1; }
  profile="${UWUDOCS_PROFILE:?UWUDOCS_PROFILE: the development profile of $id}"
  cp "$profile" "$app/embedded.mobileprovision"
  team="$(security cms -D -i "$profile" | plutil -extract TeamIdentifier.0 raw -)"
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  cat >"$work/app.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>application-identifier</key><string>$team.$id</string>
<key>com.apple.developer.team-identifier</key><string>$team</string>
<key>get-task-allow</key><true/>
</dict></plist>
PLIST
  codesign --force --sign "$identity" --timestamp=none --generate-entitlement-der --entitlements "$work/app.plist" "$app"
  codesign --verify --deep --strict "$app"
  ;;
esac
echo "$app"
