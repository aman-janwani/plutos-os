# Plutos phone app

The phone app for Plutos OS: a plain React Native app (no Expo), with `ios/` and
`android/` committed. App name "Plutos"; bundle id and application id `org.plutos.phone`;
iOS 16+, Android 8.0+ (minSdk 26).

The design is `docs/superpowers/specs/2026-12-15-plutos-mobile-app-design.md` (the plan is `docs/superpowers/plans/2026-12-15-plutos-mobile-app.md`). The link it talks to is described in `docs/design/2026-12-13-phone-control.md`.

## Commands

Run from this folder (`mobile/`):

- `npm ci`: install
- `npm run typecheck`: `tsc --noEmit`
- `npm run lint`: `eslint .`
- `npm test`: Jest
- `npm start`: Metro
- `npm run android` / `npm run ios`: build and run on an emulator or simulator
  (iOS needs `cd ios && pod install` first)

Building Android locally needs JDK 17 (newer JDKs fail Gradle).

`index.js` loads two polyfills first (`react-native-get-random-values` and `react-native-url-polyfill/auto`), so crypto randomness and a full `URL` are available to the link code.

## Release builds

The version people see is `version` in `package.json`; keep `MARKETING_VERSION` in the Xcode project the same (a test checks). The build number must grow with every upload and is given when building.

- **Android:** `./gradlew bundleRelease -PplutosBuild=42` (from `android/`). The upload key comes from four environment variables: `PLUTOS_UPLOAD_KEY_FILE`, `PLUTOS_UPLOAD_STORE_PASSWORD`, `PLUTOS_UPLOAD_KEY_ALIAS` and `PLUTOS_UPLOAD_KEY_PASSWORD`. Without them the build is unsigned. To try a release build on an emulator, use `./gradlew assembleRelease -PplutosTestSigning`, which signs it with the debug key.
- **iPhone:** pass `CURRENT_PROJECT_VERSION=42` to `xcodebuild`. Signing is not set up yet.
- **Icons and launch pictures:** `scripts/icons.sh` makes them from the brand drawing (needs `rsvg-convert`).

The store drafts are in `store/`. What is left before publishing is in `docs/superpowers/plans/2026-12-17-phone-store-release.md`.
