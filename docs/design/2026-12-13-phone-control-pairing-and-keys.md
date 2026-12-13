# Phone control: the pairing and key model

Status: **decided for the foundation PR, to be checked by an outside security review before launch.** · 13 December 2026
Part of: `2026-12-13-phone-control.md` (Option B, section 8 asks for this record). Companion: `2026-12-13-phone-control-link-protocol.md`.

Plain words first, details after. A phone and a computer that have never met share a one-time secret (the QR). They use it to prove they are talking to each other and not to the relay, they swap public keys, and the person confirms on the computer. From then on each knows the other's key and no QR is needed.

## 1. Primitives

All from one maintained library, `snow` (Noise Protocol Framework in Rust). Nothing is written by hand.

- Noise suite: `25519_ChaChaPoly_BLAKE2s` (X25519, ChaCha20-Poly1305, BLAKE2s). It runs on every phone with a small library, so the PWA can use the same suite.
- **Pairing** uses `Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s`. XX because neither side knows the other's key yet. `psk3` mixes the 32-byte QR secret into the handshake at its last message, so a handshake from someone who does not hold the secret fails.
- **Every later connection** uses `Noise_IK_25519_ChaChaPoly_BLAKE2s`. The phone (the initiator) already knows the computer's static key, and sends its own, encrypted, in the first message. One round trip.
- The phone is always the initiator. The computer is always the responder.
- The Noise prologue is the ASCII text `pikko-link/1` followed by the 16 room-id bytes, so a handshake meant for one room cannot be replayed into another.

## 2. Keys, and where they live

| Key | Made by | Kept in |
|---|---|---|
| Computer static key pair (X25519) | the link service, the first time phone control is switched on | the existing secret store (Secret Service on Linux, the login Keychain on Mac), in the item `link.state` |
| Per-phone record: the phone's public key, its name, its level, its room id, the date it was paired | written when the person taps Allow | the same item |
| Pairing secret (32 bytes) | the link service, per pairing, from the operating system's random source | memory only, and in the QR link's `#` part. Never written to disk, never sent to the relay. |
| Phone static key pair | the phone, once per pairing | the phone (PWA: IndexedDB as a non-extractable key where the browser allows, otherwise a wrapped key) |

The secret store has no list or delete call, so `link.state` is one JSON document that holds the computer's key and every phone. Removing a phone rewrites the document. The computer's private key never leaves the secret store except into the link service's memory, and is wiped with the rest of the process state on exit. Nothing in this model is logged: the link logs "phone X asked Y" with the phone's own name and no keys, ids or addresses.

On a machine with no secret store (a headless rig) the test build only (`test-hooks`) can use a 0600 file. Shipped builds have no such option.

## 3. Pairing, step by step

1. In Settings (a later PR; today the link's local control socket) the person starts pairing. The link service makes a random 128-bit **pairing room id** and a random 32-byte **pairing secret**, joins that room on the relay, and shows a QR for `https://<pwa host>/#v=1&r=<room, hex>&k=<computer public key, hex>&s=<secret, hex>&u=<relay address>`. Everything after `#` stays in the browser. The QR is good for **5 minutes** and for **one** pairing attempt that gets as far as a finished handshake.
2. The phone opens the link, makes its own key pair, and runs the `XXpsk3` handshake through the relay. Handshake message 3 carries the phone's name (at most 40 printable characters) and the protocol version, encrypted.
3. Both sides now hold the other's static key. Both also compute a **compare code**: 4 decimal digits taken from the handshake hash (`BLAKE2s` of the whole transcript, first 4 bytes read as a number, modulo 10,000, zero-padded). A relay that tampered with anything would have broken the handshake; the code is there so the person can see that the phone in their hand is the one asking (a photographed QR is enough to start a handshake, but cannot make a different phone show the same code).
4. The computer shows "**<name> wants to control this computer.** Check this code: 4821" and what the phone will be allowed (*View and approve* by default). **Nothing is stored and no request from the phone is answered until the person taps Allow on the computer.** Deny, or 2 minutes of silence, ends it and forgets the phone.
5. On Allow the link service creates the phone's record and a fresh random **session room id** (not the one in the QR), sends it to the phone inside the encrypted channel, leaves the pairing room, and waits in the session room. The QR is dead.
6. A failed handshake (wrong secret) counts as an attempt. After **5** failed attempts the pairing room is closed and the QR is dead; the person starts again. The secret is 256 bits, so this is a guard against noise, not against guessing.

## 4. Every later connection

The phone joins its session room and runs `IK` with the computer's key it saved. The link service, once it has read the phone's static key from message 1, **looks it up in `link.state`**. An unknown or removed key ends the handshake there, with no reply. A known key gets a reply and an encrypted channel. The relay never has a key.

## 5. Counters and replay

- Noise gives each direction its own message counter inside a connection, and a message that is replayed, dropped or reordered fails to decrypt. A recorded connection cannot be replayed into a later one, because every connection mixes in fresh ephemeral keys from both sides. The phone sends nothing before it has read the computer's reply (no early data in the first handshake message, which is the one message a relay could replay).
- On top of that every inner message carries a counter `n`, strictly increasing per direction per connection, starting at 1. The link service refuses a message whose `n` is not larger than the last one. This is a second wall, not the first.
- Answers to questions are **bound** to the question: an `Approve` or `Decline` is accepted only for a question id the link service has shown to that phone and that is still open. A question is open for **10 minutes** from when the link service first saw it (the same time agentd gives it), and takes **one answer only**: the first answer from any phone, or from the computer, closes it for everyone. A late or second answer is refused with a plain sentence.
- The phone's name and level that apply to a request are the stored ones, never what the phone says in a message.

## 6. Revocation

Revoking is done on the computer, which is the only party that decides (a second paired phone with *View and approve* may ask the computer to remove another phone in a later PR; it is not in this one).

- **Remove one phone:** its record is deleted from `link.state`, its live connection is told "removed" (encrypted) and closed, and its room is left. The next handshake from its key stops at the key lookup. Its open questions are not touched.
- **Remove all phones:** every record is deleted, and the computer's own key pair is **replaced**, so any phone that was only half-removed, or a copy of an old phone key, can never reach the computer again.
- **Switch phone control off:** the link service closes every room and exits. Nothing listens.
- Because the allow check is on the computer, a relay that keeps forwarding a removed phone's messages gains nothing.

## 7. What each party can see or do

| Party | Sees | Cannot |
|---|---|---|
| Relay | room ids (random), when a room is busy, sizes and times of messages | read, change, forge or replay a message; learn any key |
| Someone with the QR photo | can start a handshake during the 5 minutes | finish pairing without the person tapping Allow after comparing codes |
| A paired phone | what its level allows (the 10 requests in the link protocol) | change tiers, keys, the spend cap, "This device only", or pair or remove phones |
| The assistant | nothing here | reach the link service: it has no path to the control socket or the relay keys |

## 8. Left for later

Remote hands (its own level and switch), a second phone removing the first, push, and an outside review of this document and `pikko-link`. Two points the reviewer should look at first: the compare code's 4 digits (adequate against someone who also has the QR, because a mistaken Allow is the failure, not a guess), and the PWA's key storage.
