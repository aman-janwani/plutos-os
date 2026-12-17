# The phone app: the path to both stores

17 December 2026. For `mobile/` ("Plutos", `org.plutos.phone`). It carries on from step 5 of `docs/superpowers/specs/2026-12-15-plutos-mobile-app-design.md`. The drafts it refers to are in `mobile/store/`.

Store rules below were read on 17 December 2026. Both stores change them often, so read the linked page again before each step that depends on it.

## Where it stands

The app is complete in demo mode, and it pairs with the real link service in CI. It can't be published yet. Three things hold it, in this order:

1. **The outside security review** that this project's own documents require before a public release. Nobody is named for it yet.
2. **The relay isn't running.** Without it, a person who installs the app can only use the demo.
3. **Apple's rule 4.2.7** on remote desktop apps could be read against the relay. See "The Apple risk" below.

Test tracks with invited people don't need the review, so they come first.

## 1. What the code has and lacks

### Done on this branch

| What | Where |
|---|---|
| App icon for both phones, from the brand drawing. Before this, Android had the template's robot and the iPhone had none | `mobile/scripts/icons.sh` |
| Launch screens on the app's own dark colour. Before this, the iPhone's said "Powered by React Native" | `ios/Plutos/LaunchScreen.storyboard`, `android/…/values*/styles.xml` |
| One version number, in `package.json` (0.5.0, the roadmap's version for the phone app). The build number is given at build time | `android/app/build.gradle`, `project.pbxproj` |
| Android release signing from the environment. With no key, a release build is unsigned; before this, it was signed with the public debug key | `android/app/build.gradle` |
| A screen that fails to draw shows "Something went wrong" and a way back, instead of closing the app | `src/ui/Crash.tsx` |
| Everyday demo tasks (Downloads, bills, holiday budget) and a sample picture with nobody's name | `src/demo/` |
| Google Play's icon and feature graphic | `mobile/store/play-*.png` |
| Tests for all of this, and for the store text's length limits | `__tests__/release/` |

### Already right

| What | Evidence |
|---|---|
| Android target: API 37. New apps need [API 36 or higher since 31 August 2026](https://support.google.com/googleplay/android-developer/answer/11926878?hl=en) | `android/build.gradle` |
| iPhone build tools: CI builds with Xcode 26, and Apple has required [Xcode 26 and the version 26 SDK since 28 April 2026](https://developer.apple.com/news/upcoming-requirements/) | `.github/workflows/ci.yml`, job `mobile-ios` |
| Permission texts for the camera and Face ID | `ios/Plutos/Info.plist` |
| iPhone privacy manifest: no tracking, no collected data, and a reason for each system function the libraries use | `ios/Plutos/PrivacyInfo.xcprivacy` |
| Demo mode is one tap from the first screen, needs no computer, account or network, and is labelled on every screen | `src/ui/Welcome.tsx`, `src/ui/DemoBanner.tsx` |
| Screen reader labels, text that grows with the phone's setting, WCAG AA contrast | `src/ui/theme.ts`, `__tests__/ui/a11y.test.tsx` |

### Still to do

| # | Task | Why | Needs |
|---|---|---|---|
| C1 | **A privacy policy link inside the app** | Apple: the policy must be linked "within the app in an easily accessible manner" ([5.1.1(i)](https://developer.apple.com/app-store/review/guidelines/#5.1.1)) | The page's address (F6) |
| C2 | **Remove ML Kit from Android, or declare it.** The QR scanner's library sends device details, identifiers and performance data to Google for diagnostics ([ML Kit's own list](https://developers.google.com/ml-kit/android-data-disclosure)), and names no general way to turn that off | Otherwise the Google form must say the app collects data, and "nothing is collected" is untrue on Android | Decision D3 |
| C3 | **A control for view-only phones on the desktop**, or drop the mode. The link service can hold a phone to looking only, but the desktop's Settings page only shows the level and can't change it. The app no longer says it can | The listing doesn't mention view-only until a person can choose it | The desktop's phone page |
| C4 | **Release workflow** on a `mobile-v*` tag: build, sign, upload to TestFlight and Play internal testing. It must stop with a clear message when a secret is missing | The design's section 8 | F2, F3, F4 |
| C5 | **iPhone signing set-up**: team, distribution certificate, profile. The project has no team set | No upload without it | F2 |
| C6 | **Real phones.** The fingerprint and Face ID prompts have never been tried on a real phone; emulators can't prove them | The approval is the heart of the app | A phone of each kind, and a Plutos PC |
| C7 | **Check the final Android package again at each upload.** Checked on 17 December in an unsigned release build for real phones (arm64) and emulators (x86_64): every native library meets the [16 KB memory page rule](https://developer.android.com/guide/practices/page-sizes) that Play enforces from 1 February 2027. Permissions: internet, camera and fingerprint, plus network state from ML Kit. A permission for reading where an install came from, which a library brought in, is now removed | A library update can change both | Nothing |
| C8 | **iPad.** The project says it supports iPad, so Apple asks for [13-inch iPad screenshots](https://developer.apple.com/help/app-store-connect/reference/app-information/screenshot-specifications) and reviews it there | The app is only laid out for phones | Decision D4 |
| C9 | **Push notifications** (the design's section 7) | See section 2 | The relay, F5 |
| C10 | **A light look.** The app is dark always, by design (`src/ui/theme.ts`) | No store asks for it | Founder's wish only |
| C11 | **First TestFlight upload: read Apple's email.** The camera library contains microphone code the app never uses. Apple may ask for a microphone sentence for that alone | Don't add one unless Apple asks: the app doesn't use the microphone | F2 |
| C12 | **Crash reports.** The app sends none. Both stores show their own crash counts to the developer, which is enough for test tracks and keeps the privacy answers simple | Choose again after the test tracks | Nothing now |

## 2. What the service lacks

| Piece | State | What happens in the app today without it |
|---|---|---|
| **The relay** (`plutos-relay`) | Written, tested and tagged v0.1.0, with its set-up files. Its README says "Not deployed yet" | On the computer, Settings says "Phone control isn't available yet." and shows no code. So nobody can pair unless they run a relay of their own, and for everyone else the app is its first screen and the demo |
| **Its domain** | None. The relay needs a public name for its certificate, and release builds of the app accept only secure addresses (`src/config.ts`) | As above |
| **The page behind the QR code** | None. The code is a web address; a person who scans it with the phone's own camera should land on a page that says "Get the Plutos app" | The app's own scanner still works, because it reads only the part after `#` |
| **Push notifications** | Not written: not in the relay, the link service or the app (`pushEnabled` is always false) | The app learns of a new question only while it is open. A question lasts 10 minutes, so one can run out unseen |
| **Privacy policy and support pages** | Drafted in `mobile/store/privacy-policy.md`. Not published | Neither store accepts the app without a policy address |

The design asks the founder for an explicit yes to the server and the domain before either is bought or started.

**Notifications can wait for the test tracks, but not comfortably for the public release.** "Plutos asks, you answer from your phone" is the point of the app, and today it only works with the app open. The listing drafts say so plainly.

## 3. The Apple risk: rule 4.2.7

[Guideline 4.2.7](https://developer.apple.com/app-store/review/guidelines/#4.2.7) covers remote desktop apps. If such an app "acts as a mirror of specific software or services rather than a generic mirror of the host device", then "both the host device and client must be connected on a local and LAN-based network". It also says "Thin clients for cloud-based apps are not appropriate for the App Store."

Plutos works through a relay, from anywhere. Reasons it should pass:
- it connects only to a computer the person owns and has paired by hand;
- the picture is of the whole screen of that computer, not of one service;
- it is mostly a way to send jobs and answer questions, with a still picture, not a remote desktop.

No one can promise how a reviewer will read it. The review notes explain the three points. If Apple refuses, the fallback the design already has is the same-network connection (phase 2).

Also from the guidelines:
- **Demo mode.** [2.1(a)](https://developer.apple.com/app-store/review/guidelines/#2.1) allows a built-in demo mode instead of a demo account "with prior approval by Apple", and it must show "your app's full features and functionality". Plutos has no accounts, but the same question will come up, because the reviewer has no Plutos computer. The demo can't show pairing or the fingerprint prompt, so the notes say that, and a short video of real pairing should go with them.
- **Services must be live.** "Enable backend services so that they're live and accessible during review." So the relay comes before the App Store submission.

## 4. What only the founder can do

| # | Step | Detail |
|---|---|---|
| F1 | **The outside security review** | Choose and pay a reviewer. See below |
| F2 | **Apple** | Check that the membership is active ([99 USD a year](https://developer.apple.com/programs/enroll/)) and the agreements are accepted. Register the app id and the app's name. Make the distribution certificate, the profile and an App Store Connect key, and put them in GitHub's secrets |
| F3 | **Google Play** | Open a developer account: [25 USD, once](https://support.google.com/googleplay/android-developer/answer/6112435?hl=en), with an identity check. Choose its kind first (D1) |
| F4 | **The Android upload key** | Make it, keep a copy somewhere safe, and put it in GitHub's secrets. Google holds the final signing key, and [a lost upload key can be reset](https://support.google.com/googleplay/android-developer/answer/9842756?hl=en) |
| F5 | **The server, the domain**, and later Apple's push key and the Firebase project | Explicit yes to each |
| F6 | **The privacy policy**: who is named as responsible, a contact address, where it is published | Read by a lawyer if possible. The open points are marked in the draft |
| F7 | **The encryption questions** | See below |
| F8 | **The store questionnaires**: age rating, audience, trader status in the EU, privacy forms | Suggested answers in `mobile/store/forms.md` |
| F9 | **Pressing Submit**, in each store | Always by hand |

### The security review, in the project's own words

- `docs/superpowers/specs/2026-12-15-plutos-mobile-app-design.md`, section 9: "An outside security review of pairing, key storage, approval signatures comes before the public store release, as the phone-control design requires."
- `docs/design/2026-12-13-phone-control.md`, section 7: "an outside security review of the pairing flow before launch."
- `docs/design/2026-12-13-phone-control-pairing-and-keys.md`, status line: "to be checked by an outside security review before launch." Its section 8 names two points to look at first: the four-digit compare code, and how the phone keeps its keys.
- `README.md`, roadmap: "The phone app and agent mode for everyone, after an outside security review".

What to hand the reviewer: `mobile/src/noise`, `mobile/src/link`, `mobile/src/native`, the two `ApprovalKey` modules, `core/pikko-link`, `plutos-relay`, and the three phone-control documents.

### Encryption

The app carries its own copy of standard encryption (the `@noble` libraries), besides the phone's own. [Apple's table](https://developer.apple.com/help/app-store-connect/reference/app-information/export-compliance-documentation-for-encryption) says of "an industry standard algorithm, not provided within the Apple operating system": upload the French encryption declaration, if the app is offered in France.

The United States has its own rules, including [a yearly report for some apps, due 1 February](https://www.bis.gov/learn-support/encryption-controls/annual-self-classification). Whether Plutos falls under it, or is excused as open source or as a mass-market app, is a legal question that this plan doesn't answer. The app sets no answer in `Info.plist`, so App Store Connect will ask at the first upload.

## 5. Decisions

| # | Decision | Options | Suggested |
|---|---|---|---|
| D1 | Kind of Google account | **Organization:** needs a company and a D-U-N-S number, and [shows the company's legal name, address and phone](https://support.google.com/googleplay/android-developer/answer/13628312?hl=en). **Personal:** shows the founder's legal name and country, and needs [12 testers for 14 days in a row](https://support.google.com/googleplay/android-developer/answer/14151465?hl=en) before a public release | Organization, if a company will stand behind Plutos. Google describes it as the kind for [commercial or professional work](https://support.google.com/googleplay/android-developer/answer/13634885?hl=en). Its testing page names only personal accounts for the 12-tester rule |
| D2 | Public release without push notifications | Wait for them, or release with the limit stated | Wait. Use the test tracks meanwhile |
| D3 | ML Kit on Android | Replace it with a scanner that sends nothing, or keep it and declare what it sends | Replace it. "Nothing is collected" is worth more than the library |
| D4 | iPad | Phone only (it still runs on an iPad, in a phone-sized window), or support it | Phone only for the first release |
| D5 | The name in the stores | "Plutos", or longer if it is taken. Only registering it will tell | Register early (F2) |
| D6 | Does Google's AI rule apply? | [The policy](https://support.google.com/googleplay/android-developer/answer/14094294?hl=en) covers apps where "AI generated chatbot interaction is a central feature". Plutos shows an assistant's words, but the assistant runs on the person's computer | Ask Google during closed testing, or add a "Report this answer" link to be safe |

## 6. Order of work

Each step waits only for what its last column names.

| Step | What | Waits for |
|---|---|---|
| 1 | Merge this branch | Nothing |
| 2 | Decide D1 to D4. Start F1 (the reviewer may have a queue) and F3 (the identity check takes Google's time, not ours) | The founder |
| 3 | C2, C8 | D3, D4 |
| 4 | Relay server and domain; privacy and support pages. Then C1 | F5, F6 |
| 5 | Signing and the release workflow, with C7 as one of its steps: C4, C5 | F2, F3, F4 |
| 6 | **TestFlight, internal testers** (up to [100 people, no review by Apple](https://developer.apple.com/help/app-store-connect/test-a-beta-version/testflight-overview)) and **Play internal testing** (up to [100 people, ready within minutes](https://support.google.com/googleplay/android-developer/answer/9845334?hl=en)). The demo works here even before the relay does | Step 5, F7 |
| 7 | C6: the design's real-phone test, start to finish | Steps 4 and 6, a Plutos PC |
| 8 | Push notifications (C9), then the test in step 7 again | Step 4, the push keys (F5) |
| 9 | Fix what the security review finds | F1 |
| 10 | **Wider tests.** Play closed testing: the data safety form is needed from here on. With a personal account, 12 people stay in for 14 days, then Google looks at the request ("usually takes seven days or less"). TestFlight with outside testers: Apple reviews the first build | Steps 7 and 8, F8 |
| 11 | **Submit to both stores**, with the review notes and the video | Steps 9 and 10, the founder pressing Submit |
| 12 | Put the store links on the website and on the page behind the QR code | Both approvals |

TestFlight builds stop working after 90 days, so a long test needs a new build.

No dates are given. Steps 2, 9, 10 and 11 depend on other people, and nothing in this repository says how long they take.

## 7. Screenshots

- **Google Play** takes 2 to 8 pictures, each side from 320 to 3,840 px, the long side at most 2.3 times the short one ([rules](https://support.google.com/googleplay/android-developer/answer/9866151?hl=en)). The emulator's 1080 × 2400 fits. To be featured, Play also wants four of at least 1080 × 1920 in a 9:16 shape. The feature graphic (1024 × 500) is `mobile/store/play-feature-1024x500.png`.
- **Pictures made so far** (17 December, by a throwaway workflow on GitHub's machines, not kept): Android at 1080 × 2400, in demo mode and paired with the real link service through the real relay; iPhone at 1320 × 2868 and 1206 × 2622, demo mode only. They meet the sizes below. To make them again, the steps were the Maestro flows of `mobile/e2e` with a `takeScreenshot` after each screen and the system's demo status bar.
- **Apple** needs iPhone pictures at [1206 × 2622 or 1179 × 2556, plus a large size](https://developer.apple.com/help/app-store-connect/reference/app-information/screenshot-specifications) such as 1320 × 2868, with no transparency. They have to come from an iPhone simulator: Apple doesn't accept another phone's look ([2.3.10](https://developer.apple.com/app-store/review/guidelines/#2.3.10)).
- Use the app in use, not the welcome screen ([2.3.3](https://developer.apple.com/app-store/review/guidelines/#2.3.3)). The demo label shows in demo pictures, which is honest; pictures from a paired app don't have it.
