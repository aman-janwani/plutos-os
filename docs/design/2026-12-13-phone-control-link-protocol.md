# Phone control: the link protocol

Status: **decided for the foundation PR.** · 13 December 2026
Part of: `2026-12-13-phone-control.md` (section 8). Companion: `2026-12-13-phone-control-pairing-and-keys.md`.

Three hops, each with its own small language:

```
 phone  <--[Noise over WebSocket]--> relay <--[same bytes]--> link service --[agentd JSON lines]--> agentd
```

The relay is blind. The link service is the **only** thing on the computer that talks to agentd for a phone, and it speaks to agentd through the ordinary 0600 socket as the person's own client. The phone never gets that socket.

## 1. Relay hop

- `GET /r/<32 hex chars>` upgrades to a WebSocket. The 32 hex chars are a random 128-bit room id.
- At most **two** peers per room (the computer and one phone); a third gets HTTP 409. A room exists only while someone is in it.
- **Binary** messages are copied unchanged to the other peer, at most 256 KiB each. Text messages from clients are not allowed. The relay itself sends the Text hints `peer-joined` and `peer-left`; they are hints only and the link treats them as untrusted.
- Per-room rate limit (messages and bytes a second, with a burst). Over it, the sender is disconnected.
- The relay stores nothing and logs no ids or payloads. `GET /healthz` answers `ok`.

## 2. Framing on the WebSocket

One WebSocket binary message is one frame:

```
byte 0     frame type: 0x01 handshake, 0x02 transport
bytes 1..  handshake: kind, step, then a Noise message; transport: a Noise message
           (a Noise message is at most 65,535 bytes)
```

- **Handshake** frames are `[0x01][kind][step][Noise message]`: `kind` is `0x00` for pairing (`XXpsk3`) or `0x01` for a normal connection (`IK`), and `step` is the number of the Noise message in the handshake (a phone sends step 1 and, when pairing, step 3; the computer answers with step 2). A frame for a step 1 that arrives at any time restarts the handshake state on the computer (the relay can do that anyway; it is a denial of service at worst). A pairing frame in a phone's own room, or an ordinary connection in the pairing room, is ignored.
- **Transport** frames carry application data, encrypted. One application message may not fit in one Noise message, so the decrypted plaintext of each transport frame is `[flag][bytes]`: `flag` 0 means "last piece", 1 means "more follow". The pieces of one message arrive in order and are joined; the whole message is at most **1 MiB**, else the connection is closed.

## 3. Application messages

Each is one UTF-8 JSON object. All carry a counter `n` (strictly increasing per sender per connection, starting at 1; a lower or equal `n` is refused and counted).

Phone to computer:

```json
{"n": 7, "id": 12, "req": {"type": "ask", "text": "make my timetable"}}
```

- `id` is a number the phone chooses, echoed in the reply so it can match them.
- **Pairing message 3** (phone to computer, inside the Noise handshake) carries `{"v": 2, "name": "<name>", "approval_key": "<base64 of the 65-byte uncompressed P-256 point>"}`. The key is the phone's hardware approval key. If `v` is below 2, or the key is missing or is not a valid point, the computer stores nothing, sends `{"n":1,"refused":"Update the Plutos app"}` and ends the pairing.
- **Answers** are `{"type": "approve" | "decline", "id": "<question uuid>", "sig": "<base64>"}`. `sig` is required (at most 200 characters). It is an ECDSA P-256 signature over SHA-256 of the UTF-8 text `plutos-answer:v2:<room hex>:<question uuid>:<approve|decline>`, DER-encoded then base64 (standard alphabet, padded). `<room hex>` is the phone's own room as lowercase hex and `<question uuid>` is hyphenated lowercase. The computer checks it against the phone's stored approval key before anything reaches agentd, and refuses with "That answer couldn't be checked. Try again." if it is missing or wrong. Each question is answered once, so a recorded answer cannot be replayed.
- `req` has the same shape as agentd's `Request`, and **only these ten types are accepted**: `ask`, `do`, `stop`, `status`, `pending`, `approve`, `decline`, `history`, `subscribe`, `snapshot`.

Computer to phone:

```json
{"n": 3, "id": 12, "res": {"type": "done", "data": {"message": "..."}}}
{"n": 4, "ev": {"type": "progress", "data": {"step": 2, "text": "Opening the settings page"}}}
{"n": 5, "id": 13, "refused": "That isn't something a phone can do."}
```

- `res` is agentd's `Response` in its own shape, passed on after the filtering in section 5.
- `ev` is an event, sent only after the phone has sent `subscribe`.
- `refused` is the link service's own refusal, a plain sentence, never an internal message.
- Welcome message, sent right after any handshake: `{"n":1,"hello":{"protocol":2,"name":"<computer's name>","level":"view_and_approve"}}`.
- Sent once when the phone is removed, just before the connection closes: `{"n":k,"ev":{"type":"revoked"}}`.

## 4. The allow-list

Enforced in `pikko-link` on the **decoded** request, in this order. Anything that fails any step is answered `refused` and nothing reaches agentd.

1. The connection has a stored phone record (checked again on every message, so removing a phone takes effect at once).
2. `req.type` is one of the ten names, by exact match on the text. Every other `type`, including every current and future agentd request (`set_tier`, `set_cloud_key`, `set_pref`, `set_cloud_cap`, `set_device_only`, `empty_staging`, `invoke`, `clear_safe_mode`, `undo`, `look`, `set_job_model`, `summarise_page`, `suggest_command`, `group_windows`, `tiers`, `get_prefs`, `spend`, `made_apps`) is refused.
3. The phone's level allows that type:

| Level | Types |
|---|---|
| View only | `status`, `pending`, `history`, `subscribe`, `snapshot` |
| View and approve | the above and `ask`, `do`, `stop`, `approve`, `decline` |

4. The link service **builds a fresh agentd request** from the fields it understands; it never forwards the phone's JSON. Fields are fixed or limited: `ask` is `text` only (at most 4,000 characters; no streaming, no structured replies); `do` is `goal` only (at most 1,000 characters) and `allow_while_shared` is always false, so a phone cannot override the "your screen is being shared" stop; `approve` and `decline` need an `id` that is an open question (see the keys record, section 5). Every request is stamped `from` = the phone's stored name, so History can say who asked.
5. Requests are limited to 20 a minute per phone (the phone is a person, not a script), and 4 at once.

Replies pass through a second filter: `done` text and `needs_approval` and `session` and `pending` and `history` and `status` and `snapshot` and `refused` and `error` are forwarded; `status.features` and anything not in that list is not. Events are forwarded only if they are `progress`, `question`, `question_closed`, `session` or `status`.

## 5. Versioning

- The link protocol has its own number, **2**, carried in the `hello` and in the pairing handshake. A phone that is newer than the computer sees a lower `protocol` in `hello` and must hide what it cannot use. Messages gain optional fields only; an unknown field is ignored; an unknown `type` is refused, never guessed at.
- Version 2 (over 1): pairing message 3 carries `approval_key`, and every `approve` and `decline` carries `sig` (section 3). A computer at 2 refuses to pair a phone that speaks 1.
- agentd's own `PROTOCOL_VERSION` is separate. This work moves it from 3 to 4: new, optional, additive things only (`progress`, `question` and `question_closed` events, the `snapshot` request and reply, and `by` on History items). An agentd at 3 or less answers a `snapshot` request with `Error` (unknown type), which the link passes on as "not supported on this computer".

## 6. Time and size limits at a glance

| What | Limit |
|---|---|
| QR validity | 5 minutes, one attempt |
| Question | 10 minutes, one answer |
| Pairing wait after the handshake | 2 minutes for Allow |
| A message | 1 MiB; one Noise piece 65,535 bytes; one WebSocket frame 256 KiB |
| Requests | 20 a minute, 4 at once per phone |
| Pictures (`snapshot`) | one redacted JPEG, about 720 px wide, quality 60, at most 300 KB |

## 7. The link service's other doors

- **agentd:** the Unix socket, as the person. Subscribes once and fans events out to the phones that asked.
- **Local control socket** (0600, in the person's own runtime folder, `pikko/link.sock`; JSON lines such as `{"cmd":"pair_start"}`, which answers with the QR link's `#` part: `v=1&r=<room>&k=<computer key>&s=<secret>&u=<relay url>`): start and cancel pairing, show the pairing request and its compare code, Allow or Deny, list phones, set a phone's level, remove one or all. Used by Settings and the `pikko` command later; **never reachable from a phone**.
- **Switch:** the service does nothing unless the file `~/.config/pikko/phone-control-on` exists. The systemd unit is shipped but not enabled.
- **Settings card:** Settings, AI & privacy, "Control from your phone" drives the switch file and the control socket above (switch, pairing QR, the Allow prompt, the list of phones, Remove, Remove all phones). The shell asks `{"cmd":"status"}` every 3 seconds while the switch is on and shows a phone dot in the menu bar while a phone is connected. Two small files beside the switch hold the only configuration, and neither has a default: `link-relay` (the Plutos relay's `wss://` address) and `link-pwa` (the phone page's `https://` address, which the QR link starts with). Until both are set the card says "Phone control isn't available yet" and offers nothing.
