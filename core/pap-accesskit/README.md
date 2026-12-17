# pap-accesskit

The Plutos Agent Protocol (PAP) for toolkits that already speak AccessKit: it
turns their tree updates into PAP frames and PAP invokes into AccessKit action
requests.

On Linux, `PapAdapter` puts a window's tree on its `plutos_agent_v1` ring, as
AccessKit's own adapters put it on the platform's accessibility bus: make one
per window (after the surface has its `xdg_toplevel` role) and give it every
`TreeUpdate`. The conversion alone works without a desktop:

    cargo run -p pap-accesskit --example hello

`examples/conformance.rs` is a small AccessKit app with a window that passes
the PAP conformance app (`core/pap-conformance`); the rig runs it in
`desktop/docker/cc-tests/t_pap_conformance.sh`.

- Spec: [`docs/design/2026-12-15-plutos-agent-protocol.md`](../../docs/design/2026-12-15-plutos-agent-protocol.md)
