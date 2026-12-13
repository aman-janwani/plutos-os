# Plutos phone

The phone side of phone control: an installable web app (a PWA) that pairs with a Plutos
computer by QR and then sends tasks, answers questions and shows the screen, through the
end-to-end encrypted relay. View-and-approve level only (design record
`docs/design/2026-12-13-phone-control.md`, section 7).

Preact and TypeScript, bundled by esbuild like `desktop/ui`, with the Heart brand tokens.

## Layout

| Path | What |
|---|---|
| `src/noise/` | Noise `XXpsk3` and `IK` (25519, ChaChaPoly, BLAKE2s) as a small state machine over `@noble` primitives |
| `src/link/` | framing, the QR link, pairing, the reconnecting client, key storage (IndexedDB), message shapes |
| `src/state/app.ts` | the app's state and actions (tasks, questions, the picture, pairing) |
| `src/ui/` | the screens: Tasks, Questions, Screen, and the pairing and removed states |
| `src/push.ts`, `src/sw.js` | content-free push: the interface and the service worker's handler only |
| `tests/unit` | vitest: framing, QR link, keys, protocol, app logic |
| `tests/screens` | Playwright on made-up state: goldens, behaviour, axe |
| `tests/interop`, `tests/e2e` | the real `pikko-linkd` and the real `plutos-relay` (tag v0.1.0) |

## Commands

```
npm ci
npm run check            # types and unit tests
npm run build            # dist/
npx playwright test screens          # screens (goldens: add --update-snapshots to change them)
npm run test:interop     # Node: the phone's handshake against pikko-linkd and plutos-relay
npx playwright test e2e  # the app in a browser against the same
```

The interop and e2e tests need `cargo`. They build `pikko-linkd` from this checkout
(`core/`, feature `test-hooks`, which gives it a file instead of the Keychain) and
`plutos-relay` from its `v0.1.0` tag, cloned into `phone/.cache/` (set `PLUTOS_RELAY_BIN`,
`PLUTOS_RELAY_DIR` or `PIKKO_LINKD_BIN` to use your own builds).

## Configuration and hosting

Nothing is configured in the build. The relay's address comes from the QR (`u=`), and every
URL in the app is relative, so `dist/` can be served from the root of a host or from a
sub-path. The page that the QR opens is the `link-pwa` address the computer is set up with
(see the link protocol record).

It is not deployed. To serve it later: a static host over HTTPS (service workers, WebCrypto and
IndexedDB need a secure context), for example GitHub Pages under the plutos-operating-system
organisation, publishing `phone/dist` from a workflow on the release branch. No server code is
needed. The page's Content-Security-Policy allows only `wss:` connections (plus `ws:` to
localhost for tests); a host that can set headers should send the same policy.
