# pap-accesskit

The Plutos Agent Protocol (PAP) for toolkits that already speak AccessKit: it
turns their tree updates into PAP frames and PAP invokes into AccessKit action
requests.

The conversion is here and works without a desktop:

    cargo run -p pap-accesskit --example hello

The part that puts the frames on a Wayland surface (`plutos_agent_v1`) is not
written yet, so an app can't use this crate on Plutos today.

- Spec: [`docs/design/2026-12-15-plutos-agent-protocol.md`](../../docs/design/2026-12-15-plutos-agent-protocol.md)
