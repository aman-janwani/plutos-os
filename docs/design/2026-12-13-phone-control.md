# Phone control: design

Status: **options for the founder to pick from. Nothing is built.** · 13 December 2026
Builds on: `2026-11-27-pikko-os-design.md` (7.10 computer control, 5.2 tiers and approvals), `2026-11-30-pikko-desktop-core.md` (Settings, sign-in), `2026-12-12-menu-bar-background-items.md` (section 6 seams) and the Settings board ("Control from your phone" card).

The product is being renamed Plutos OS. This doc says Plutos in prose. Crate, socket and path names (`pikko-agent`, `agentd`) are unchanged until the rename lands.

**Decision (2026-12-13): Option B.** The founder picked the end-to-end encrypted relay. The MVP is the slice in section 7: a PWA first, at the view-and-approve level. The other questions in section 9 stay open; until they are answered, work follows the suggestions there. The relay is not deployed until the founder says yes to a named server.

## 1. What this is for

A student has a Plutos computer: a real PC, or a $3 cloud VM with no screen and no keyboard. They want to use it from their phone:

1. send the assistant a task ("make my timetable, then email it to me");
2. watch it work (steps, not a wall of logs);
3. approve or deny the questions it asks ("Delete 5 files?");
4. see the screen, at least as a still picture;
5. later, type or click for it.

For a cloud VM this is not a nice extra. The phone is the main way in, so it has to work from anywhere.

## 2. Goals and non-goals

**Goals**
- Works with the computer behind a home router, a campus network or a cloud provider, with no router setup.
- The phone can do **only** what the person allows it, and the computer says so (the Settings card: "Everything it does shows here first").
- Approvals on the phone are exactly as strict as on the computer: same question text, same "where it runs" label, same limits.
- Whoever runs any server in the middle (Pikko, a cloud provider) cannot read tasks, replies, screenshots or approvals.
- Pairing and revoking take seconds and need no account.
- Fits the existing agentd. No second brain: the phone is another client of the same assistant.

**Non-goals**
- Running Plutos itself on a phone (main design: "Phones and tablets" are out).
- The KDE Connect row (send files, see phone notifications). That is a different feature, phone to computer.
- A full remote desktop product (file transfer, audio, clipboard sync, multi-monitor). Not in the first three phases.
- Controlling a computer that is switched off or asleep. (Wake-on-LAN or "start my VM" is an open question, section 9.)
- Sharing a computer with another person. One person, several phones.
- Remote typing into password fields. That stays on the computer, as in 7.10.4.

## 3. What exists today (checked in the code)

| Thing | Where | What it means here |
|---|---|---|
| agentd serves **one JSON line per message over a Unix socket**, made 0600 in a 0700 folder. No login. Whoever can open the socket is the user. | `core/pikko-ipc/src/lib.rs`, `core/pikko-agent/src/paths.rs`, `core/agentd` | The phone must **never** get this socket. It needs a separate gate that speaks a smaller language. |
| `Request` has `Ask`, `Approve{id}`, `Decline{id}`, `Pending`, `Look`, `Do`, `Stop`, `Subscribe`, `History`, `Undo`, `Status`... and also `SetCloudKey`, `SetTier`, `SetPref`, `SetDeviceOnly`, `EmptyStaging`, `Invoke`. | same | The gate allows a short list and refuses the rest. |
| `Response::NeedsApproval {id, summary, details, not_run, approve_label, where}` and `PendingQuestion`. Questions wait "for `approve <id>` or `decline <id>`, **from any connection, even after the asker left**" (`computer/consent.rs`). | same | The approval model already fits a second client. A phone can answer a question the shell raised. |
| Tiers: `JustDoesIt`, `AsksFirst`, `Off`, `UserOnly` (`auth.*`, `payment.*`, `account.signin` are never done by the assistant). | `core/pikko-agent/src/tier.rs` | The phone can answer `AsksFirst` only. `UserOnly` never reaches a phone. |
| `Subscribe` events today: `CloudUse`, `DeviceOnly`, `Changed`. Events "never carry what the person typed, file names or key material". | `events.rs` | **Gap:** no event for task progress, and no event when a question appears. The phone needs both. |
| `Do {goal}` runs a screen session; `SessionView {phase, text, step, estimate}`; limits of 40 steps, 10 minutes, spend cap; `Stop`. | `core/pikko-ipc`, `computer/session.rs` | Progress text already exists in plain words. It is not pushed to subscribers yet. |
| `Look` returns a text **description**, not a picture. The PNG is taken by `pikko-input-helper` (up to 64 MB on its private socket), redacted by `computer/redact.rs` (password boxes), and used only inside agentd. | `computer/*` | **Gap:** a new request that returns a redacted, shrunk image. It must reuse the same redaction, so the phone never sees what the model never saw. |
| Settings board: "Phone: Pixel 8 paired" in the menu bar, "Control from your phone" card with a switch and "Pair another phone". | `AppSettings.dc.html` | The UI is already drawn. Pairing lives there. |
| Menu bar doc, section 6: "a connected phone" is a future field of `BackgroundView`. | `2026-12-12-menu-bar-background-items.md` | The "a phone is connected" dot is a planned seam. |
| Cloud VMs: the same OS image, no physical display. | main design | Needs a virtual display session for screenshots. Assumed to exist. Checked in the VM work, not here. |

## 4. Threat model

Assets: the person's files and accounts on the computer, their assistant-provider credentials and spend, and their privacy.

| Attacker | What they try | What stops them (in every option) |
|---|---|---|
| **Someone who has the unlocked phone** (friend, thief, partner) | Approve deletes, send tasks, watch the screen | The app asks for the phone's fingerprint or screen lock for every approval and when it opens. The computer shows "Pixel 8 approved this" in History and a dot in the menu bar. **Remote hands** (typing, clicking) is a separate switch, off by default. Revoke from the computer, or from a second paired phone. This one cannot be fully stopped. We make it small, visible and quick to undo. |
| **A stolen or photographed pairing code** | Pair their own phone | The QR works once, expires in 5 minutes, and its secret never goes to a server (it sits in the link's `#` part). Even with the secret, pairing is **not finished until the person taps Allow on the computer**, which shows the phone's name and a short code to compare on both screens. A stranger's pairing request shows up as a request nobody expected. |
| **A malicious or hacked relay or signalling server** | Read traffic, replay or change approvals, pretend to be the computer | Only options B and C have one. Everything between phone and computer is end-to-end encrypted and signed with keys that were exchanged in the QR, never through the server. Each approval is tied to its question id, the phone's key and a counter, and expires. The server can drop messages or see sizes and times. It cannot read or forge. |
| **Someone on the same network** (cafe, hostel Wi-Fi, campus) | Watch, fake the computer, brute-force pairing | The same end-to-end keys, so the LAN is treated as hostile. No open port on the computer in B and C. Pairing codes have 128 bits, with limited attempts. In A, the computer's key is pinned from the QR, so a fake computer fails. |
| **A lost or sold phone** | Keep control forever | Revoke on the computer: the phone's key is deleted and its sessions end. A phone that is revoked cannot come back without a new QR. Approvals expire (10 minutes) and need the phone's own lock. |
| **A lost or sold computer or VM** | Use the phone link | The computer's key lives with agentd. On a VM, deleting the VM ends it. A new owner starts with no paired phones (factory reset clears them). |
| **The assistant itself** (a page or file tells it to do something) | Approve its own question | The phone's approve action can only be sent by a paired phone's key. Text from the screen, files and pages is data, as in 7.10. The assistant cannot reach the gate. |
| **Phishing the person** ("tap Allow to fix your account") | Trick them into pairing | The Allow prompt is on the computer, in plain words, and says what a phone can do. Defaults are "view and approve", never "remote hands". |

Always true, in every option:
- The gate is a **separate process** from agentd, with its own small allow-list. A bug in it cannot call `SetCloudKey` or `SetTier` because those are not in its code path.
- The phone **cannot** change tiers, keys, spend cap, "This device only", or pair other phones. These need the computer.
- The phone **cannot** type into password fields or approve `UserOnly` actions.
- No tokens, keys or addresses in logs. The gate logs only "phone X asked Y".

## 5. The three options

All three share a **link service** on the computer, a small process that is the only thing that talks to agentd for the phone:

```
 phone app  <== encrypted ==>  [ path ]  <== encrypted ==>  link service  --Unix socket-->  agentd
                                                              (allow-list,
                                                               per-phone rules)
```

What differs is the path in the middle, and what the phone app is.

### Option A: Local only. QR pairing, direct connection on the same network

```
 phone --(Wi-Fi, same router)--> link service on the computer
         Noise over WebSocket, computer's public key pinned from the QR
```

- **How it works.** The computer listens on a local port. Its QR holds its local address, its public key and a one-time secret. The phone connects straight to it. Everything is encrypted with a Noise handshake (the computer's key is pinned, the secret proves the phone scanned the real QR). No server at all.
- **Phone app.** Must be **native** (Android and iOS). A web page cannot do it well: a PWA must be served over https, and an `https` page may not talk to a plain `ws://` address on the local network (mixed content). A local certificate would need a certificate authority the phone trusts, or a browser warning every time.
- **Pair and revoke.** QR on the computer, scan, tap Allow on the computer. Revoke deletes the phone's key. No server to tell.
- **Can control.** Everything in section 6. The phone must be on the same network, so Remote hands and live screen work well.
- **Approvals.** Fine on the same Wi-Fi. **Away from home, nothing works.** Push notifications for approvals cannot be sent without a server (or the phone has to be on the network already).
- **Screen view.** Best of the three: raw LAN bandwidth, 20 to 60 ms, so a smooth live view is easy (JPEG or H.264).
- **Cost to run.** Zero for Pikko.
- **Work.** About 9 to 11 person-weeks: link service 3, native Android and iOS app 5 to 6, pairing UI 1, security review 1.
- **Why not.** It does **not** work for cloud VMs, which is the "$3 cloud computer" headline, and not on campus Wi-Fi that isolates devices (many do). It also needs two native apps and app-store review on day one.

### Option B: End-to-end encrypted relay run by Pikko  (picked)

```
 phone app --wss--> [ Pikko relay ] <--wss-- link service on the computer
                      sees only:               (outbound connection only,
                      random room id,           no open port)
                      ciphertext, sizes, times
        keys: exchanged in the QR; Noise between phone and computer
```

- **How it works.** The link service opens one outbound WebSocket to the relay and waits in a "room" named by a random 128-bit id. The phone joins the same room. The relay copies bytes between the two. Nothing else. No accounts, no logins, no database of users: a room exists while the computer is connected.
- **Crypto.** Noise (`XX` with the QR secret mixed in, for pairing; `IK` for every later connection, since both sides now know each other's key). Each message has a counter, so replays fail. Both ends keep the other's public key, and the relay never does anything with them.
- **Phone app.** **Start as a PWA**, then wrap it in a thin native shell later if needed.
  - PWA pros: nothing to install from a store, one code base for Android and iOS, ships as fast as a web page, and updates instantly. The shared code can also be reused by the Plutos web UI work.
  - PWA cons: on iOS, notifications work only after "Add to Home Screen", and background sockets are killed, so approvals depend on push; Web Crypto on older phones needs a small library for X25519 (about 30 KB).
  - Native shell later (Capacitor or similar) gets reliable push, biometric prompts and the camera for the QR without a prompt each time.
- **Pair and revoke.**
  1. Settings: "Pair another phone". The computer shows a QR and says "5 minutes".
  2. The phone scans it with its normal camera. The link opens the web app. The one-time secret is in the `#` part, which the browser never sends to a server.
  3. The phone and computer run the handshake through the relay.
  4. The computer says "**Pixel 8 wants to control this computer.** Check this code: 4821", with the phone's name and what it will be allowed. The person taps **Allow** on the computer.
  5. The phone appears in the Settings list with its level: *View only*, *View and approve* (default), *Remote hands*.
  - Revoke: Settings, "Remove". Done at once, because the computer is the one that decides. Also "Remove all phones" and a switch for "Phone control" (already on the board). A second paired phone can remove the first one. The relay can also drop a room, but the real control is that the computer no longer answers that key.
- **Can control.** Everything in section 6, from anywhere with data.
- **Approvals UX.** A push (content-free: "Plutos has a question", sent through Apple and Google, which therefore see only that a ping happened). Tapping opens the card, which shows the same words as the computer: summary, details, "Runs on this computer" or "Uses the cloud", and a button labelled with `approve_label`. Fingerprint to confirm. Answering on the phone clears the card on the computer, and the reverse. Limits: expires after 10 minutes; one answer only.
- **Screen view.** Not video at first: **a still picture on request and after each step** (JPEG, shrunk to about 720 px wide, redacted, about 40 to 80 KB). Delay: about 150 to 400 ms through the relay plus capture time. A "Live" button streams about 1 to 2 pictures a second while the screen is open, about 80 to 200 MB an hour. That is fine for a task you are watching, too much to leave on.
- **Cost to run.** One small server (the relay is a dumb forwarder; one $5 to $20 a month machine holds tens of thousands of idle sockets), plus data out. Rough: a person who watches 5 hours a month is about 0.5 to 1 GB, which is cents. Idle presence costs almost nothing. Push is free. Plan for about **$0.01 to $0.05 per user per month**, well inside the $3. Needs two regions at scale and a rate limit per room to stop abuse. Honest unknown: how many people keep Live on.
- **Work.** About **6 to 8 person-weeks** to the MVP in section 7 (relay 1, link service and protocol 2, agentd additions 1, PWA 2, security review and tests 1 to 2). Remote hands and live view add about 3 more.
- **Risks.** Pikko now runs something that must stay up (a relay outage means no phone control, though the computer still works). We must keep the relay dumb on purpose so there is little to attack. Metadata (when a computer is online, how big messages are) is visible to us, and we say so in Settings.

### Option C: Use something that already exists

Two variants. The first is a real candidate. The second is rejected.

**C1. WebRTC with a small signalling server**

```
 phone <---- direct peer to peer (DTLS, UDP) ----> link service
   \                                                  /
    '--> [ Pikko signalling: swaps offers ] <--------'
         TURN relay when a direct route fails
```

- **How it works.** Phone and computer find each other through a tiny signalling server, then talk directly. The fingerprints of both ends' DTLS certificates are in the QR, so the signalling server cannot slip in. A data channel carries tasks and approvals. A video track can carry the screen.
- **Phone app.** A PWA works well: WebRTC is built into every phone browser. That is the strongest part of this option.
- **Pair and revoke.** Same as B (QR, then Allow on the computer, remove from the list).
- **Screen view.** The best path for a **live** screen: H.264 or VP8 video at 10 to 30 frames a second, adaptive, about 0.3 to 1.5 Mbit/s, direct delay about 50 to 150 ms. The browser does the decoding for free.
- **The catch is the network.** Direct links fail often on **campus, hostel and mobile-carrier networks** (carrier-grade NAT, UDP blocked). Those are exactly our users. Typically 10 to 30% of connections need a TURN relay that carries the whole video, so the "free peer to peer" saving partly goes away and we run a relay anyway (TURN servers like coturn, plus the signalling server). Connection set-up is slow and flaky to debug (ICE, firewalls, sleeping phones). Notifications still need push.
- **Cost to run.** Signalling is tiny. TURN costs the same as option B's relay, but only on the 10 to 30% of sessions that need it, and the traffic is heavier because it is video. About the same total as B for the typical student.
- **Work.** About 8 to 10 person-weeks (signalling 1, WebRTC in the link service 3, video capture and encode in the helper 2 to 3, PWA 2, plus a lot of network testing).
- **Fit.** A good **phase 2** for the live screen, started over B's channel as the signalling path. Not a good first step: two moving parts before a student can send a single task.

**C2. Pair through the person's chat app (a bot in a messenger)** (rejected)

- The chat provider **can read everything** (bot chats are not end-to-end encrypted), and it would see screenshots and approvals. This breaks the rule that no middle server reads anything. It adds a third party to approvals, depends on bot rules and price changes that we do not control, and cannot show a live screen or a good approval card. It is quick to build (about 2 weeks) and not safe enough. If wanted, it can be an **opt-in "notify me" channel for task finished only**, with no content. Not a way to control.

### Side by side

| | A. Local only | B. E2E relay | C1. WebRTC |
|---|---|---|---|
| Works away from home | no | **yes** | yes (often needs TURN) |
| Works for cloud VMs | no | **yes** | yes |
| Works on campus Wi-Fi | no (devices isolated) | **yes** (plain https/WSS) | sometimes (needs TURN) |
| Server that sees plaintext | none | none (ciphertext only) | none |
| Server Pikko runs | none | relay | signalling and TURN |
| Phone app | native only | **PWA first**, native later | PWA |
| Push for approvals | no | yes | yes |
| Still picture | fast | fast enough | fast |
| Live screen | **best** | OK at 1 to 2 pictures a second | **best** (real video) |
| Running cost per user | $0 | about $0.01 to $0.05 a month | about $0.02 to $0.08 a month |
| Time to MVP | 9 to 11 weeks | **6 to 8 weeks** | 8 to 10 weeks |
| Main risk | does not meet the cloud VM goal | we run a service | network debugging |

## 6. What the phone can control (all options)

Done by the link service's **allow-list** of agentd requests, per phone level.

| Level | Phone can | Agentd request used | New work in agentd |
|---|---|---|---|
| **View only** | see status, progress, History, the screenshot | `Status`, `History`, `Pending`, `Subscribe` | progress and question events; a `Snapshot` request |
| **View and approve** (default) | all of the above, plus send a task, answer questions, stop a session | `Ask`, `Do`, `Stop`, `Approve`, `Decline` | tag each action with who asked ("from Pixel 8") |
| **Remote hands** (off by default, per phone, and the computer shows a bar while it is on) | send clicks and typed text as the person (not as the assistant) | a new narrow request, going through the same helper | new; passes through the same redaction and password-field rules; never into a password field; pauses the assistant, as 7.10.3 does |

Never available from a phone (the gate has no code path for them): `SetCloudKey`, `SetTier`, `SetPref`, `SetCloudCap`, `SetDeviceOnly`, `EmptyStaging`, `Invoke`, `ClearSafeMode`, pairing another phone, and any `UserOnly` action.

Every phone action is written to History as "from <phone name>", and the menu-bar item shows a phone dot while one is connected.

## 7. Recommendation: Option B, then C1 for live video

**Pick B.**

1. It is the only option that meets the headline need: a $3 cloud computer that you control from anywhere. A does not. C1 gets there but only after a TURN relay, which is B plus more.
2. It keeps the promise that nothing in the middle can read your work. The relay only sees ciphertext.
3. It can start as a **PWA**: no store review, one code base for Android and iOS, and updates the same day. Students will use it on cheap phones.
4. Its channel can **carry WebRTC signalling later**, so C1's live video drops in as phase 2 without a redesign.
5. It is the quickest of the three to a first thing a student can use (6 to 8 weeks) and the cheapest to run per user.

**What we give up:** Pikko must keep a relay up, and A's zero cost and best latency. A can come back later as a free shortcut inside B ("if the phone is on the same network, go direct").

### MVP slice of Option B

The smallest slice that is real and safe: **send a task, see progress, approve or deny, view a screenshot.** View and approve level only. No typing or clicking. No live video.

| Piece | What it does in the MVP |
|---|---|
| **Relay** | Rooms by random id, copies bytes, rate limits, one region. No storage. |
| **Link service** (new small process, started by agentd's user session) | Outbound connection to the relay. Noise handshake and per-phone keys, kept in the secret store agentd already uses. The allow-list: `Ask`, `Do`, `Stop`, `Status`, `Pending`, `Approve`, `Decline`, `History`, `Subscribe`, `Snapshot`. Everything else refused. Counters and expiry on approvals. |
| **agentd additions** (additive only, as the protocol rule requires: optional fields, bump `PROTOCOL_VERSION`) | (1) a `Progress` event with the `SessionView` text and step; (2) a `Question` event when a `NeedsApproval` is raised, and a `QuestionClosed` event when it is answered anywhere; (3) `Snapshot` returning one redacted, shrunk JPEG (about 720 px, quality 60), taken through the same helper and redaction as `Look`, refused when screen access is off; (4) "who asked" on History items. |
| **Settings** | The board's "Control from your phone" card: switch, "Pair another phone" (QR, 5 minutes, Allow prompt with the compare code), a list of phones with Remove. Menu-bar phone dot. |
| **Phone PWA** | Three screens: *Tasks* (type a task, see steps as plain sentences and which are done), *Questions* (the approval card, fingerprint to answer), *Screen* (the latest picture, a refresh button, and one picture after each step). Push for "Plutos has a question" and "Task finished". |
| **Push** | Content-free web push. The app opens and fetches the real question over the relay. |
| **Tests and review** | Property tests for the allow-list (every refused request stays refused), replay and expiry tests, an outside security review of the pairing flow before launch. |

Done when: a student scans the QR, taps Allow on a real PC and on a cloud VM, sends "make my timetable", watches the steps, answers a "Delete 5 files?" question from the phone, sees the picture, then removes the phone and finds that its next message is refused.

Phase 2 (about 3 weeks each): **Remote hands**; **Live view** with WebRTC video (C1) and the same-network shortcut; a native shell for reliable push and biometrics.

## 8. Things to build first, whichever option is picked

- The **link service allow-list** and the agentd events are the same work in A, B and C1. They are the part that matters most for safety, and they are cheap to start.
- Written records once a pick is made: one for the pairing and key model, one for the link protocol.

## 9. Open questions for the founder

1. **Pick:** B (recommended), A, or C1? And is a PWA first acceptable, or do you want native apps from day one?
2. **Who runs the relay:** Pikko only, or also let a user point at their own relay (useful for people who do not trust us, cheap to allow because it holds no secrets)?
3. **Metadata:** is it acceptable that the relay can see "this computer was online at these times, and sent this many bytes"? We would say so in Settings.
4. **Account:** pairing here needs no Plutos account. Do you plan one (for example to find a lost VM or to remove all phones from a website)? An account makes "lost phone" easier but adds a login people can attack.
5. **Phone approval limits:** which `AsksFirst` actions should still need the computer even when the phone is allowed? Suggested: deleting more than a few files and anything that raises the spend cap.
6. **Lock screen:** may a notification say what the question is, or only "Plutos has a question"? Suggested: only the latter.
7. **Cloud VM sleeping:** if the $3 VM is stopped to save money, should the phone be able to start it? That needs a provider account and may be a billing decision.
8. **Remote hands:** build it in phase 2, or leave it out of the product? It is the riskiest feature with a stolen unlocked phone.
9. **Names and domains:** the relay and PWA need a Plutos domain; this waits on the rename.
10. **Countries and stores:** any region where an end-to-end encrypted relay needs a legal check before launch?
