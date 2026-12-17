# Answers for the stores' forms

**Draft, 17 December 2026.** Each answer is taken from what the code does today, with the place that shows it. Paths are in this repository; `relay:` means the `plutos-relay` repository at v0.1.0. Check again if a library or the relay changes. The founder fills in and confirms the real forms.

## What leaves the phone

| What | Where to | Evidence |
|---|---|---|
| Jobs, answers, picture requests | The person's own computer, encrypted end to end | `mobile/src/link/protocol.ts:8`, `mobile/src/link/channel.ts` |
| The phone's name and public keys | The person's own computer, at pairing, encrypted | `mobile/src/link/pairing.ts:85` |
| The connection itself: internet address, random room number, sizes and times | The relay. Not logged, not stored | `mobile/src/link/room.ts:58`; `relay:src/lib.rs:2`; `relay:deploy/Caddyfile:1` |
| Device details, identifiers, scanner performance | Google, from ML Kit. Android only, when the scanner is used | `mobile/src/ui/Scanner.tsx:22`; the library's `android/build.gradle:145`; [Google's list](https://developers.google.com/ml-kit/android-data-disclosure) |

Nothing else opens a connection: the app's only network call is the one in `room.ts:58`. There are no analytics, ads or crash reports among the dependencies (`mobile/package.json`).

## What stays on the phone

| What | Evidence |
|---|---|
| The pairing record, in the Keychain or Keystore, this device only | `mobile/src/link/keystore.ts:56` |
| The approval key, in security hardware, used only after the person's check | `mobile/ios/Plutos/ApprovalKey.swift:101`, `mobile/android/app/src/main/java/org/plutos/phone/ApprovalKeyModule.kt:173` |
| Tasks, questions and pictures: in memory only | `mobile/src/state/app.ts:80` |
| No Android backup | `mobile/android/app/src/main/AndroidManifest.xml:11` |

## Apple: App Privacy

**Suggested answer: Data Not Collected.**
- Apple counts data as collected when it is sent off the phone "in a way that allows you and/or your third-party partners to access it for a period longer than what is necessary to service the transmitted request in real time" ([definition](https://developer.apple.com/app-store/app-privacy-details/)).
- Messages can't be read by the relay. The connection details are used only while connected, and not kept.
- ML Kit is not in the iPhone app (`mobile/react-native.config.js:8`).
- Tracking: **No** (`mobile/ios/Plutos/PrivacyInfo.xcprivacy:42`).
- OPEN: this is true only if the real relay runs as its code says, with no logs at the hosting company's own proxy or firewall. Check when it is set up.

## Google: Data safety

Needed from closed testing on; apps only in internal testing don't fill it in ([source](https://support.google.com/googleplay/android-developer/answer/10787469?hl=en)).

**With ML Kit, as the code is today:**

| Question | Answer |
|---|---|
| Does the app collect or share any of the required data types? | **Yes** |
| Types | Device or other IDs; App info and performance: diagnostics. OPEN: match these to Google's own ML Kit guidance on the day |
| Collected or shared | Collected, by a library. Google says ML Kit doesn't pass it to others |
| Purpose | Analytics (Google: "diagnostics and usage analytics") |
| Required or optional | OPEN: the scanner is the normal way to pair, so "required" is the careful answer |
| Encrypted on the way | **Yes** |
| Can people ask for it to be deleted? | OPEN: the project doesn't hold it. Google does |

**If ML Kit is replaced (recommended):** the answer is **No data collected, no data shared**. Messages that only the sender and receiver can read, with no one in between able to, are outside Google's form, by its own rules.

Either way: a privacy policy link is required.

## Google: app access

Say that parts of the app are restricted, because the real use needs a paired computer. Paste `android/app-access.txt`.

## Google: other declarations

| Question | Answer | Evidence |
|---|---|---|
| Ads | No | `mobile/package.json` |
| Advertising ID | No. The built package doesn't ask for it | as above |
| Sensitive permissions | None. The app's own list is internet and camera; the key storage library adds fingerprint, and ML Kit adds network state. Checked in a built package | `mobile/android/app/src/main/AndroidManifest.xml:3` |
| Account creation and deletion | No accounts | there is no sign-in screen: `mobile/src/ui/Root.tsx` |
| Target audience | OPEN. Suggested: 18 and over, which avoids the children's rules. The app suits younger people too, so this is the founder's choice | |
| News, health, finance, government | None | |
| AI-generated content | OPEN (plan, D6) | |

## Age rating, both stores

Suggested answers: no violence, sexual content, gambling, drugs or medical content in the app itself, and no purchases.

OPEN, to answer with care: the app shows an assistant's words and pictures of the person's own screen, which can contain anything that person has on it. If a form asks about an assistant or chatbot, or unrestricted web access, the first is **yes** and the second is **no**: the phone has no browser.

## Apple: encryption

The app uses standard encryption that is not only the phone's own (`mobile/package.json`: `@noble/ciphers`, `@noble/curves`, `@noble/hashes`; `mobile/src/noise/noise.ts`).

OPEN: the legal answer is the founder's. See the plan, section 4. `Info.plist` deliberately has no answer in it, so App Store Connect asks each time.

## Listing fields that aren't text

| Field | Suggested |
|---|---|
| Category | Utilities (Apple), Tools (Google). Second choice: Productivity |
| Price | Free |
| Support address | OPEN: a page with a way to reach a person |
| Website | https://plutos-operating-system.github.io |
| Copyright | OPEN |
| Feature graphic (Google, 1024 × 500) | `play-feature-1024x500.png`: the logo on the app's dark colour |
