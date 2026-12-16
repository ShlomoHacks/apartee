#!/usr/bin/env bash
# Signed, notarised release of the Mac app (build plan, card 12.1).
#
# Needs, once:
#   - a "Developer ID Application" certificate in the login Keychain (Xcode → Settings →
#     Accounts → Manage Certificates → + → Developer ID Application);
#   - an App Store Connect API key (Users and Access → Integrations → App Store Connect API,
#     Developer role), with its .p8 file kept OUTSIDE the repo;
#   - ~/.apartee-release.env (outside the repo, never committed):
#       export APPLE_API_ISSUER="<issuer id>"
#       export APPLE_API_KEY="<key id>"
#       export APPLE_API_KEY_PATH="$HOME/.appstoreconnect/AuthKey_<key id>.p8"
#
#   - the update signing key (card 12.2), also in ~/.apartee-release.env:
#       export TAURI_SIGNING_PRIVATE_KEY_PATH="$HOME/.tauri/apartee-updater.key"
#       export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="<its password>"
#     Back both up: without them, installed Macs can never take another update.
#
#   - the GitHub repository releases go to (the app looks for updates there), and the
#     GitHub CLI signed in to it (gh auth login), also in ~/.apartee-release.env:
#       export APARTEE_GITHUB_REPO="<owner>/<repo>"
#     Without it the build works and never looks for updates.
#
#   - Google Calendar sign-in (card 14.1), also in ~/.apartee-release.env: the OAuth client
#     ("Desktop app") of your Google Cloud project, built into the app:
#       export APARTEE_GOOGLE_CLIENT_ID="<id>.apps.googleusercontent.com"
#       export APARTEE_GOOGLE_CLIENT_SECRET="<its secret>"
#     Without them the build works, with no "Connect Google Calendar" option.
#
# Then: scripts/release-mac.sh                      build, sign, notarise, check
#       scripts/release-mac.sh --publish notes.txt  also publish it as a GitHub release, which every
#                                                   Mac takes as an in-app update (bump the version first)
#
# The eval gate (product plan #2) runs first: the newest public eval result
# of the current prompt (src-tauri/evals/public/results-*.json) must pass scripts/eval-gate.ts: no
# more than 2 points below the best earlier pass rate, and no none / not_in_kb case that passed
# there failing. How to run the eval: the header of src-tauri/src/copilot/eval.rs.
#       scripts/release-mac.sh --skip-eval-gate "<reason>" [--publish notes.txt]
#                                                   release anyway; the reason is printed
# Tauri signs with the hardened runtime and the entitlements in src-tauri/entitlements.plist,
# notarises the app and staples it; this script then signs, notarises and staples the DMG,
# and checks everything the way Gatekeeper will.
set -euo pipefail
cd "$(dirname "$0")/.."

PUBLISH=""
NOTES=""
SKIP_GATE=""
while [ $# -gt 0 ]; do
  case "$1" in
    --publish)
      PUBLISH=1
      NOTES="${2:-}"
      [ -n "$NOTES" ] && [ -f "$NOTES" ] || { echo "--publish needs a file with what's new (shown on the Mac before installing)."; exit 1; }
      NOTES="$(cd "$(dirname "$NOTES")" && pwd)/$(basename "$NOTES")"
      shift 2 ;;
    --skip-eval-gate)
      SKIP_GATE="${2:-}"
      [ -n "$SKIP_GATE" ] || { echo "--skip-eval-gate needs a reason, in quotes."; exit 1; }
      shift 2 ;;
    *) echo "Unknown option: $1 (see the top of this script)."; exit 1 ;;
  esac
done

export PATH="$HOME/.cargo/bin:$PATH"

# Tests and translations before anything is built (pilot audit MAC-18): a release never ships
# with a failing unit test or a French or Spanish string missing. Not skippable.
echo "== Unit tests"
(cd src-tauri && cargo test --lib -q) || { echo "Unit tests failed: no release."; exit 1; }
echo "== Translations"
bun scripts/i18n-check.ts | grep -v "^  bare" || true
bun scripts/i18n-check.ts | grep -q "0 missing translations" || { echo "French or Spanish strings are missing: no release."; exit 1; }

# The eval gate: the eval tests what ships, and what ships is no worse than before.
if [ -n "$SKIP_GATE" ]; then
  echo "== Eval gate SKIPPED: $SKIP_GATE"
else
  echo "== Eval gate"
  bun scripts/eval-gate.ts \
    || { echo "Eval gate failed: no release. Fix it, or pass --skip-eval-gate \"<reason>\"."; exit 1; }
fi

[ -f "$HOME/.apartee-release.env" ] && source "$HOME/.apartee-release.env"

if [ -z "${APPLE_SIGNING_IDENTITY:-}" ]; then
  APPLE_SIGNING_IDENTITY="$(security find-identity -v -p codesigning | sed -n 's/.*"\(Developer ID Application: [^"]*\)".*/\1/p' | head -1)"
fi
[ -n "$APPLE_SIGNING_IDENTITY" ] || { echo "No 'Developer ID Application' certificate in the Keychain. Create it in Xcode first."; exit 1; }
for v in APPLE_API_ISSUER APPLE_API_KEY APPLE_API_KEY_PATH; do
  [ -n "${!v:-}" ] || { echo "$v isn't set: put it in ~/.apartee-release.env (see the top of this script)."; exit 1; }
done
[ -f "$APPLE_API_KEY_PATH" ] || { echo "The API key file isn't at $APPLE_API_KEY_PATH."; exit 1; }
export APPLE_SIGNING_IDENTITY APPLE_API_ISSUER APPLE_API_KEY APPLE_API_KEY_PATH
# The update bundle's signature (checked by the Mac against the key in tauri.conf.json).
[ -f "${TAURI_SIGNING_PRIVATE_KEY_PATH:-}" ] || { echo "The update signing key isn't set: TAURI_SIGNING_PRIVATE_KEY_PATH in ~/.apartee-release.env."; exit 1; }
export TAURI_SIGNING_PRIVATE_KEY="$(cat "$TAURI_SIGNING_PRIVATE_KEY_PATH")"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}"
echo "Signing as: $APPLE_SIGNING_IDENTITY"
if [ -n "${APARTEE_GITHUB_REPO:-}" ]; then
  export APARTEE_GITHUB_REPO
  echo "Updates from: github.com/$APARTEE_GITHUB_REPO"
elif [ -n "$PUBLISH" ]; then
  echo "--publish needs APARTEE_GITHUB_REPO in ~/.apartee-release.env."; exit 1
else
  echo "Updates: off (APARTEE_GITHUB_REPO isn't set)"
fi
if [ -n "${APARTEE_GOOGLE_CLIENT_ID:-}" ]; then
  export APARTEE_GOOGLE_CLIENT_ID APARTEE_GOOGLE_CLIENT_SECRET="${APARTEE_GOOGLE_CLIENT_SECRET:-}"
  echo "Google Calendar sign-in: on"
else
  echo "Google Calendar sign-in: off (APARTEE_GOOGLE_CLIENT_ID isn't set)"
fi

bun install --frozen-lockfile
bun tauri build --bundles app,dmg

BUNDLE=src-tauri/target/release/bundle
APP="$BUNDLE/macos/Apartee.app"
DMG="$(ls -t "$BUNDLE"/dmg/*.dmg | head -1)"

# The DMG itself: signed, notarised and stapled, so it opens without a warning too.
codesign --force --sign "$APPLE_SIGNING_IDENTITY" --timestamp "$DMG"
xcrun notarytool submit "$DMG" --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER" --wait
xcrun stapler staple "$DMG"

echo "== Checks"
codesign --verify --deep --strict --verbose=2 "$APP"
codesign -d --entitlements - --xml "$APP" 2>/dev/null | plutil -p - || true
codesign -dv "$APP" 2>&1 | grep -E 'Authority=Developer ID|flags=.*runtime|TeamIdentifier'
spctl --assess --type execute --verbose=4 "$APP"
xcrun stapler validate "$APP"
spctl --assess --type open --context context:primary-signature --verbose=4 "$DMG"
xcrun stapler validate "$DMG"

# The update bundle: the same notarised, stapled app, and its signature.
UPDATE="$BUNDLE/macos/Apartee.app.tar.gz"
[ -f "$UPDATE" ] && [ -f "$UPDATE.sig" ] || { echo "No signed update bundle at $UPDATE(.sig)."; exit 1; }
CHECK_DIR="$(mktemp -d)"
tar -xzf "$UPDATE" -C "$CHECK_DIR"
xcrun stapler validate "$CHECK_DIR/Apartee.app"
spctl --assess --type execute "$CHECK_DIR/Apartee.app"
rm -rf "$CHECK_DIR"
echo "== Ready: $DMG"
echo "== Update bundle: $UPDATE"

if [ -n "$PUBLISH" ]; then
  VERSION="$(sed -n 's/^  "version": "\(.*\)",$/\1/p' src-tauri/tauri.conf.json)"
  ARCH="$(uname -m | sed 's/arm64/aarch64/')"
  TAG="v$VERSION"
  ASSET="Apartee_${VERSION}_${ARCH}.app.tar.gz"
  echo "== Publishing $TAG ($ARCH) on github.com/$APARTEE_GITHUB_REPO"
  # What the updater reads (tauri-plugin-updater's static format): the newest version, its
  # notes, and per platform the download and its signature.
  LATEST="$(mktemp -d)/latest.json"
  NOTES_TEXT="$(cat "$NOTES")" SIG="$(cat "$UPDATE.sig")" \
  URL="https://github.com/$APARTEE_GITHUB_REPO/releases/download/$TAG/$ASSET" \
  VERSION="$VERSION" ARCH="$ARCH" bun -e '
    const e = process.env;
    console.log(JSON.stringify({
      version: e.VERSION,
      notes: e.NOTES_TEXT,
      pub_date: new Date().toISOString(),
      platforms: { [`darwin-${e.ARCH}`]: { signature: e.SIG, url: e.URL } },
    }, null, 2));
  ' > "$LATEST"
  cp "$UPDATE" "$(dirname "$LATEST")/$ASSET"
  gh release create "$TAG" --repo "$APARTEE_GITHUB_REPO" --title "Apartee $VERSION" --notes-file "$NOTES" \
    "$DMG" "$(dirname "$LATEST")/$ASSET" "$LATEST"
  echo "== Published: https://github.com/$APARTEE_GITHUB_REPO/releases/tag/$TAG"
fi
