#!/bin/bash
# Build, patch Info.plist, and re-sign Rtype.app
set -e

APP="target/release/bundle/osx/Rtype.app"
PLIST="$APP/Contents/Info.plist"

echo "==> cargo bundle --release"
~/.cargo/bin/cargo bundle --release

if [[ ! -f "$PLIST" ]]; then
  echo "Bundle output missing: $PLIST" >&2
  exit 1
fi

echo "==> Patching Info.plist"
/usr/libexec/PlistBuddy -c "Add :LSUIElement bool true" "$PLIST" 2>/dev/null || \
  /usr/libexec/PlistBuddy -c "Set :LSUIElement true" "$PLIST"

/usr/libexec/PlistBuddy -c "Add :NSMicrophoneUsageDescription string 'Rtype needs microphone access to record your voice input.'" "$PLIST" 2>/dev/null || \
  /usr/libexec/PlistBuddy -c "Set :NSMicrophoneUsageDescription 'Rtype needs microphone access to record your voice input.'" "$PLIST"

/usr/libexec/PlistBuddy -c "Add :NSSpeechRecognitionUsageDescription string 'Rtype uses speech recognition to show a live transcription while you record.'" "$PLIST" 2>/dev/null || \
  /usr/libexec/PlistBuddy -c "Set :NSSpeechRecognitionUsageDescription 'Rtype uses speech recognition to show a live transcription while you record.'" "$PLIST"

echo "==> Ad-hoc codesign"
codesign -s - --force --deep "$APP"

echo ""
echo "Done: $APP"
echo "Run: open $APP"
