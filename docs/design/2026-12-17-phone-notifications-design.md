# Phone control: notifications

Status: **approved by the founder, 17 December 2026.** Building has started; nothing is deployed and no keys exist yet.
Builds on: plutos-os `docs/design/2026-12-13-phone-control*.md` (three docs); plutos-mobile `docs/2026-12-15-plutos-mobile-app-design.md` §7 and, on `store-ready`, `docs/2026-12-17-phone-store-release-plan.md` (C9, D2, F5; the plan moved from `docs/superpowers/plans/`).

## Decisions at a glance

| # | Question | Recommended | Rejected |
|---|---|---|---|
| 1 | Who sends | A small **push service** (`plutos-push`, in the plutos-relay repo), its own container on the relay's server | Inside the relay process; the computer sending directly |
| 2 | What a push carries | **Only "a question is waiting"**: a fixed text key, no id, no names | Encrypted question shown on the lock screen; silent wake-up pushes |
| 3 | Tokens | Phone → computer **inside the encrypted link**; kept in the phone's record in the computer's secret store; deleted with the phone. Push service keeps no list | A token list on our server; sealed tokens (later, if review asks) |
| 4 | When | One push per question, only to phones that can answer and aren't looking, at most one a minute per phone | Push always; "task finished" pushes in v1 |
| 5 | Expired question | **Stays expired** (10 min). The push expires with it; the app lists it under "Missed" | A longer limit for phones |
| 6 | Lock-screen answers | **No, for anything.** The notification only opens the app | Approve/Decline buttons |
| 7 | Self-hosted relay | Push still goes via Plutos's push service by default; asked once, can be turned off; the app says why when off | Own push keys for the store app (impossible) |
| 8 | Android without Google Play services | No push; the app says so (already designed) | A permanent background connection |

## 1. What the person sees

The app is closed; the computer asks "Move 6 bills into one folder?". The phone shows **"Plutos: Your computer has a question. Open Plutos to answer."** A tap opens the app, which fetches the real question through the relay; the fingerprint approves, as today.

## 2. The path, and what a push carries

```
 agentd --question--> link service (computer)
                        | HTTPS {platform, token, kind:"question", expires_in}
                        v
                  push service (Plutos) --> APNs (Apple) / FCM (Google) --> phone
 tap --> app --> relay --> link service: real question over Noise, as today
```

**Who sends: a separate push service.** It holds Apple's push key and Google's service-account key and nothing else, at `https://<relay host>/push`.
- *Not the relay process:* a relay bug then can't leak the keys, and one crashing doesn't stop the other.
- *Not the computer:* every computer would need Plutos's keys, which would leak.
- *Not its own server yet:* no gain at 30 users; it can move later.

**What it carries.** The push service builds the whole message; the computer only picks `kind` (`question` in v1) and how long it stays valid.

To Apple (headers `apns-push-type: alert`, `apns-priority: 10`, `apns-topic: org.plutos.phone`, `apns-expiration` = now + time left, `apns-collapse-id: q`):
```json
{"aps":{"alert":{"title-loc-key":"PUSH_Q_TITLE","loc-key":"PUSH_Q_BODY"},
        "sound":"default","interruption-level":"time-sensitive","thread-id":"q"}}
```
To Google (FCM HTTP v1):
```json
{"message":{"token":"<token>","android":{"priority":"high","ttl":"<seconds left>s","collapse_key":"q",
  "notification":{"title_loc_key":"push_q_title","body_loc_key":"push_q_body","channel_id":"questions","tag":"q"}}}}
```
- The words live in the app (`loc-key`): the push holds a key name, not text.
- **No question id, no computer name, no count.** The app learns everything after it connects.
- One collapse id: three questions show as one notification. The expiry stops a late delivery.
- "Time sensitive" passes Focus modes (the question dies in 10 minutes); the person can turn it off.

**Who sees what**

| Party | Sees | Never sees |
|---|---|---|
| Lock screen | "Plutos: Your computer has a question" | what the question is |
| Plutos push service | the phone's token, the computer's IP address, the time, "question" | question, task, file names |
| Apple / Google | our app on that phone got a ping, when, the fixed key names, the size (they already know the phone and its account) | anything about the task |
| Relay | unchanged (room ids, sizes, times); never tokens | — |

*Rejected: the encrypted question on the lock screen.* Apple allows it (an app extension decrypts it within about 30 seconds). But anyone holding the phone reads the question (phone-control question 6 advised against that), and it adds a key for the security review. Maybe later, as a switch, off by default.
*Rejected: silent wake-up pushes.* Apple requires priority 5 and delivers them when the battery allows: late or never.

## 3. Tokens

- **Getting it.** After pairing, the app asks permission (iPhone; Android 13+ `POST_NOTIFICATIONS`), gets its APNs token or FCM registration (Google is moving these to Installation IDs; both are opaque strings), and sends `{"type":"push_token","platform":"apns"|"fcm","token":"…"}` **inside the Noise link** whenever it changed. Apple says to fetch it at every launch, never cache it.
- **Keeping it.** In that phone's record in `link.state`, in the secret store the link already uses. Never logged.
- **Sending it.** With each push request. The push service keeps no list and logs no tokens.
- **Removing it.** Removing a phone deletes its record, token included (as today); "Remove all" also replaces the computer's key. When the app is told it was removed, it deletes its own token. Apple's `410 Unregistered` or Google's `UNREGISTERED` makes the push service answer `gone`, and the computer clears the token.
- **A stolen token** is only an address; sending needs Plutos's keys. A thief can only use our push service to send, within its limits, the fixed text to that one phone. A tap opens the app, which talks only to its own paired computer, so no fake question is possible. A nuisance at worst.
- *Rejected: sealed tokens* (encrypted to the push service). Adds little, since a raw token is useless without our keys.

## 4. Abuse, cost and outages

**The computer decides; the push service only enforces limits.**
- Push only for a new question, only to *View and approve* phones (view-only can't answer), **once per question per phone**.
- Not while the person is looking. A new link message, `presence {visible}`, is sent when the app comes to the front or goes to the back, and every 30 s while it is in front. There is no push if the phone said visible in the last 60 s. An open socket doesn't count, because a backgrounded app's socket can be half-dead. The relay's `peer-left` hint is never trusted.
- At most **1 push per phone per minute** and 20 an hour; a second question in that minute rides on the first. A runaway assistant asking 100 questions makes a handful of pings.
- Push service down or slower than 2 s: one retry after 30 s, then give up. The question still waits on screen; agentd never blocks.

**The push service:** per token 3 at once, then 1 a minute, 30 a day (APNs tokens compared in lower case, so a re-cased token shares its limit); per caller address 60 a minute; per network (IPv4 /24, IPv6 /48) 120 at once, then 4 a second, so a few addresses can't use up the global cap; a global cap of 1,000 at once, then 200 a second, below Apple's and Google's limits. When a table of tracked tokens is full, entries back at rest are dropped first, so a new phone is never shut out; the cost is that a flood can reset one token's day count, which still leaves Apple's own per-device limit. A connection is closed after 60 s. Over a limit it answers `busy`. Apple itself refuses too many sends to one token (`429`). Fixed payloads; unknown fields or bodies over 1 KB are refused. Nothing is stored, so a restart loses only counters.

**Many phones per computer:** each has its own room and token and gets the same rules. The first answer from anywhere closes the question; the others see "already answered". The link has no phone limit today; pushes go to at most **5** phones per computer.

**Relay outage:** both containers go down together, which is acceptable: a push is useless if the phone can't then reach the relay. The computer works as before.

**Cost:** Apple's push service is included in the membership; FCM is "No-cost" on Firebase's free plan; the push service fits on the relay's server ($5–20 a month, already planned). **Extra cost ≈ $0.**

## 5. Expired questions and lock-screen answers

**Expired stays expired.** agentd's 10 minutes and the link's 10 minutes don't change: the screen, the files or the person's mind may have moved on.
- The push carries the same expiry, so Apple and Google never deliver it late.
- A notification already shown can't be reliably pulled back (Apple lets the app remove notifications only while it runs). So on tap the app says "This question expired. Plutos didn't do it." or "Already answered on your computer", and on opening it clears its notifications.
- A **Missed** list comes from History (agentd records `Settled::Expired`). No "ask again" in v1.

**No lock-screen answers, for anything:**
1. An Approve button needs the question on the lock screen.
2. Every answer is signed by the phone's approval key, which needs a fresh fingerprint for each use. A lock-screen button can't ask for one: Apple's "authentication required" option means only "phone unlocked".
3. Delete, send and spend are exactly what a thief holding an unlocked phone would tap.

Even "Decline" stays in the app for v1. It still needs a signature.

## 6. Self-hosting

Apple ties pushes for the store app to Plutos's team and `org.plutos.phone`; Google ties them to Plutos's Firebase project. **A self-hosted relay can't push to the store app with its own keys.** So:
- The computer gets a push address separate from the relay address: a `link-push` file holding an address or `off`, with Plutos's push service as the default.
- When the person sets their own relay, Settings asks once: "Notifications still go through Plutos's push service. It sees when your phone is pinged and your computer's internet address, never what was asked. Keep / Turn off."
- The welcome message tells the app `push: on | off | unavailable`. The app shows "Notifications are off on your computer" or "Your computer can't send notifications", with the reason.
- Someone who builds their own app (own app id, team and Firebase project) can run `plutos-push` with their own keys. This goes in the README; the store app doesn't support it.

## 7. Founder-only steps

Claude does none of these. Keys go straight from the console into the server's secret store, entered by the founder, never through chat.

| # | Step | Cost |
|---|---|---|
| P1 | **Apple:** turn on Push Notifications for `org.plutos.phone`; make an APNs key limited to that app and to production (Apple offers topic- and environment-specific keys), plus a sandbox one for debug builds. Store the `.p8` file, Key ID and Team ID | $0 beyond the 99 USD/year membership |
| P2 | **Firebase:** a free Spark project; add the Android app; `google-services.json` goes into the app build; a service-account key with FCM send rights goes to the server | $0, no payment method |
| P3 | **Domain:** nothing extra; push uses the relay's address (F5) | in F5 |
| P4 | **Server:** nothing extra; the relay's machine (F5) | in F5 |
| P5 | **Yes to deploy** the push container with P1 and P2's keys | exact command shown first |
| P6 | **Store forms, privacy page:** Firebase Messaging brings Firebase Installations (a per-install id; app version and SDK details to Google). Google doesn't say how to list that in Play's data safety form; founder decides (like D3). The privacy page gains section 2's table | $0 |

## 8. Work split, in order

Each step is one small PR, with its tests.

**0.** This design merges into plutos-os `docs/design/`.

**`plutos-relay`**
- **R1. `plutos-push`, fake sender.** `POST /push {v:1, platform, token, kind, expires_in_secs}` → `ok | gone | busy | off` (`off` without keys). *Tests:* golden payload bytes; unknown fields, kinds and big bodies refused; expiry capped at 600 s; each rate limit; a log-capture test that no token is ever printed.
- **R2. Apple client.** HTTP/2; signing token refreshed every 40 min (Apple: 20–60); `410`/`BadDeviceToken` → `gone`, `429` → `busy`. *Tests:* a local fake HTTP/2 server checks exact headers, token age, error mapping.
- **R3. Google client.** Service-account login, FCM v1 send, `UNREGISTERED` → `gone`. *Tests:* as R2.
- **R4. Deploy.** A read-only `push` container with keys as read-only files; Caddy routes `/push`. *Tests:* `image-test.sh` (`/healthz`, normal user, writes nothing). Tag `v0.2.0`.

**plutos-os `core/pikko-link`** (after R1; tests use the fake sender)
- **L1. Protocol 3, additive.** `push_token`, `presence`; `hello` gains `push`; the token lives in the phone record. *Tests:* token survives restart, gone after remove and remove-all; protocol-2 phones still work.
- **L2. When to push.** `push.rs`: a pure decision function (time passed in, as in `questions.rs`), the sender, `link-push`; History keeps expired questions' text. *Tests:* a table test per rule in section 4; end to end with the real relay and fake push service: away → exactly one push with the right expiry; visible, view-only or removed → none; `gone` clears the token; push service down → the question still answerable.
- **L3. Settings card.** Each phone shows "Notifications: on/off"; the self-host question from section 6. *Tests:* the card's screen tests.

**`plutos-mobile`** (after L1)
- **A1. Native wiring.** iPhone: push and time-sensitive capabilities, a small token module. Android: Firebase Messaging (check RN 0.89 support), `POST_NOTIFICATIONS`, a "Questions" channel. Texts in both string files. *Tests:* Jest with a fake module; both CI builds; the package check (C7) shows only expected permissions.
- **A2. Token and presence.** Ask after the first pairing, with one screen saying why; send token and `presence`; delete the token when removed; an old computer gives "Update Plutos on your computer to get notifications". *Tests:* state tests; interop against the real `pikko-linkd`.
- **A3. The tap.** Connect, then the question, "expired" or "already answered", the Missed list; clear notifications. *Tests:* screen tests; `xcrun simctl push` on the iPhone simulator.
- **Real phones** (store plan step 8, after P1–P5): "Delete 5 files?" with the app closed on an iPhone and an Android phone; an expired question; one answered on the computer while its notification shows.

## 9. Sources (read 17 December 2026)

Apple:
- [Sending requests to APNs](https://developer.apple.com/documentation/usernotifications/sending-notification-requests-to-apns)
- [Token-based connection](https://developer.apple.com/documentation/usernotifications/establishing-a-token-based-connection-to-apns)
- [Handling responses](https://developer.apple.com/documentation/usernotifications/handling-notification-responses-from-apns)
- [Generating a remote notification](https://developer.apple.com/documentation/usernotifications/generating-a-remote-notification) ("Don't include customer information or any sensitive data")
- [Modifying delivered notifications](https://developer.apple.com/documentation/usernotifications/modifying-content-in-newly-delivered-notifications)
- [Registering with APNs](https://developer.apple.com/documentation/usernotifications/registering-your-app-with-apns)
- [Time sensitive](https://developer.apple.com/documentation/usernotifications/unnotificationinterruptionlevel/timesensitive)
- [authenticationRequired](https://developer.apple.com/documentation/usernotifications/unnotificationactionoptions/authenticationrequired)

Google:
- [About FCM messages](https://firebase.google.com/docs/cloud-messaging/concept-options) (TTL 0–28 days, default 4 weeks)
- [Android priority](https://firebase.google.com/docs/cloud-messaging/android-message-priority)
- [Message reference](https://firebase.google.com/docs/reference/fcm/rest/v1/projects.messages)
- [Managing registrations](https://firebase.google.com/docs/cloud-messaging/manage-tokens)
- [AndroidConfigV2](https://firebase.google.com/docs/cloud-messaging/send/v2-api) (still a preview, so not used)
- [Pricing](https://firebase.google.com/pricing)
- [Play data disclosure](https://firebase.google.com/docs/android/play-data-disclosure)
- [Android 13 permission](https://developer.android.com/develop/ui/views/notifications/notification-permission)

**Not confirmed:**
- The Time Sensitive entitlement needing no Apple approval (its page didn't load).
- TestFlight builds using Apple's production servers (from memory).
- `xcrun simctl push` on this Mac's Xcode.
- React Native Firebase support for RN 0.89.
- FCM's per-project sending limits.
- How Play's form should list Firebase Installations.
