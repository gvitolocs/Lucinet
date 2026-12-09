#!/bin/sh
# Build-time check of the built app: its name, its icon, and the icon's sizes. It runs on a Mac against a built
# LucinaNet.app (no device, no simulator) and prints one line per check; exit 0 only if all hold.
#
#   ios/LucinaNet/scripts/check-app-bundle.sh <path to LucinaNet.app> [<path to ios/LucinaNet>]
set -u
app="${1:?usage: check-app-bundle.sh <LucinaNet.app> [<ios/LucinaNet dir>]}"
src="${2:-$(cd "$(dirname "$0")/.." && pwd)}"
fail=0
ok() { echo "ok    $1"; }
bad() { echo "FAIL  $1"; fail=1; }
plist="$app/Info.plist"

name=$(/usr/libexec/PlistBuddy -c "Print :CFBundleDisplayName" "$plist" 2>/dev/null)
[ "$name" = "Lucinet" ] && ok "CFBundleDisplayName is Lucinet" || bad "CFBundleDisplayName is '$name', not Lucinet"

# The version is one text in project.yml and equals the crate's, which is what the store listing will say.
crate=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$src/../../crates/lucinanet-ios/Cargo.toml" 2>/dev/null | head -n 1)
short=$(/usr/libexec/PlistBuddy -c "Print :CFBundleShortVersionString" "$plist" 2>/dev/null)
build=$(/usr/libexec/PlistBuddy -c "Print :CFBundleVersion" "$plist" 2>/dev/null)
[ "$short" = "0.1.0" ] && ok "version is 0.1.0" || bad "CFBundleShortVersionString is '$short', not 0.1.0"
[ "$short" = "$crate" ] && ok "version matches the crate ($crate)" || bad "version '$short' differs from the crate's '$crate'"
[ "$build" = "1" ] && ok "build is 1" || bad "CFBundleVersion is '$build', not 1"

# The privacy manifest is in the bundle, declares no tracking and no collected data, and names its API categories.
manifest="$app/PrivacyInfo.xcprivacy"
if [ -f "$manifest" ] && plutil -lint "$manifest" >/dev/null 2>&1; then
  ok "privacy manifest is in the bundle and valid"
  [ "$(/usr/libexec/PlistBuddy -c 'Print :NSPrivacyTracking' "$manifest" 2>/dev/null)" = "false" ] && ok "manifest: no tracking" || bad "manifest: NSPrivacyTracking is not false"
  [ -z "$(/usr/libexec/PlistBuddy -c 'Print :NSPrivacyCollectedDataTypes' "$manifest" 2>/dev/null | grep -v '^Array {$' | grep -v '^}$')" ] && ok "manifest: no collected data" || bad "manifest: collected data is declared"
  for category in FileTimestamp SystemBootTime UserDefaults; do
    grep -q "NSPrivacyAccessedAPICategory$category" "$manifest" && ok "manifest declares $category" || bad "manifest lacks $category"
  done
else
  bad "no valid PrivacyInfo.xcprivacy in the app"
fi

# Permissions the app can really be asked for (a web page's camera, microphone and location) have plain-words strings.
for key in NSCameraUsageDescription NSMicrophoneUsageDescription NSLocationWhenInUseUsageDescription; do
  [ -n "$(/usr/libexec/PlistBuddy -c "Print :$key" "$plist" 2>/dev/null)" ] && ok "$key is set" || bad "$key is missing"
done

icon=$(/usr/libexec/PlistBuddy -c "Print :CFBundleIcons:CFBundlePrimaryIcon:CFBundleIconName" "$plist" 2>/dev/null)
[ "$icon" = "AppIcon" ] && ok "CFBundleIcons names AppIcon" || bad "CFBundleIcons:CFBundlePrimaryIcon:CFBundleIconName is '$icon', not AppIcon"

# The compiled catalogue must hold the AppIcon with its three renditions (any, dark, tintable).
cars="$app/Assets.car"
if [ -f "$cars" ]; then
  info=$(xcrun assetutil --info "$cars" 2>/dev/null)
  count=$(printf '%s' "$info" | grep -c '"Name" : "AppIcon"')
  [ "$count" -ge 1 ] && ok "Assets.car contains AppIcon ($count entries)" || bad "Assets.car has no AppIcon"
  for appearance in UIAppearanceDark ISAppearanceTintable; do
    printf '%s' "$info" | grep -q "$appearance" && ok "Assets.car has the $appearance rendition" || bad "Assets.car lacks the $appearance rendition"
  done
else
  bad "no Assets.car in the app"
fi

# The source renditions: 1024 x 1024, no alpha channel, all three present (Xcode asks for one 1024 pt icon per
# appearance; it makes every smaller size itself).
set_dir="$src/Sources/Assets.xcassets/AppIcon.appiconset"
for f in icon dark tinted; do
  png="$set_dir/$f.png"
  if [ ! -f "$png" ]; then bad "$f.png is missing"; continue; fi
  w=$(sips -g pixelWidth "$png" | awk '/pixelWidth/ {print $2}')
  h=$(sips -g pixelHeight "$png" | awk '/pixelHeight/ {print $2}')
  a=$(sips -g hasAlpha "$png" | awk '/hasAlpha/ {print $2}')
  [ "$w" = 1024 ] && [ "$h" = 1024 ] && [ "$a" = no ] && ok "$f.png is 1024x1024 with no alpha" || bad "$f.png is ${w}x${h}, hasAlpha=$a"
done

exit $fail
