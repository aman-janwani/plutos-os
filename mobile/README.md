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
