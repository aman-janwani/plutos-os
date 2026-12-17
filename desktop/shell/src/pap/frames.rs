//! What the shell does to a page's PAP frames before its surface encodes
//! them (plain logic, no GTK, so it is tested anywhere):
//!
//! - Shell trees are see-only (Question 4's default): every node's action
//!   indices and every verb descriptor are dropped, whatever the page sent.
//!   The helper drops them again for a shell source.
//! - A shell page has no documents.
//!
//! A node's bounds stay in the surface's own pixels, its root's too: the
//! helper adds the surface's place on the screen, which the compositor says
//! (F15).

use pikko_app_bridge::PapPageFrame;

/// `f` as the shell passes it on: no action anywhere, and no documents.
pub fn see_only(f: PapPageFrame) -> PapPageFrame {
    match f {
        PapPageFrame::Snapshot(mut s) => {
            s.actions = None;
            s.documents = None;
            for n in &mut s.nodes {
                n.actions = None;
            }
            PapPageFrame::Snapshot(s)
        }
        PapPageFrame::Diff(mut d) => {
            d.actions = None;
            for u in &mut d.upserts {
                u.actions = None;
            }
            PapPageFrame::Diff(d)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pikko_app_bridge::{
        PapDiffFrame, PapPageNode, PapParamKind, PapRect, PapRisk, PapRole, PapSettleFrame,
        PapSnapshotFrame, PapUndoKind, ParamSpecView, VerbDescriptorView,
    };

    fn node(id: u64) -> PapPageNode {
        PapPageNode {
            id,
            key: None,
            role: None,
            role_raw: None,
            name: None,
            description: None,
            value: None,
            states: None,
            bounds: None,
            children: None,
            actions: None,
            relations: None,
            text: None,
            row_count: None,
        }
    }

    fn rect(x: i32, y: i32, w: i32, h: i32) -> PapRect {
        PapRect { x, y, w, h }
    }

    fn verb() -> VerbDescriptorView {
        VerbDescriptorView {
            index: 100,
            id: "dock.open".into(),
            label: "Open".into(),
            params: vec![ParamSpecView {
                name: "app".into(),
                kind: PapParamKind::String,
                choices: None,
            }],
            risk: PapRisk::Change,
            undo: PapUndoKind::None,
            shortcut: None,
        }
    }

    /// The dock's page: a root at its own (0, 0) and one pressable item.
    fn dock_snapshot() -> PapPageFrame {
        let mut root = node(1);
        root.role = Some(PapRole::Pane);
        root.bounds = Some(rect(0, 0, 1440, 96));
        root.children = Some(vec![2]);
        root.actions = Some(vec![1]);
        let mut files = node(2);
        files.role = Some(PapRole::Button);
        files.name = Some("Files".into());
        files.bounds = Some(rect(600, 16, 64, 64));
        files.actions = Some(vec![1, 2, 7, 100]);
        PapPageFrame::Snapshot(PapSnapshotFrame {
            seq: 1,
            root: 1,
            nodes: vec![root, files],
            focus: None,
            actions: Some(vec![verb()]),
            more: false,
            documents: Some(vec!["tok-1".into()]),
        })
    }

    fn diff(seq: u64, upserts: Vec<PapPageNode>) -> PapPageFrame {
        PapPageFrame::Diff(PapDiffFrame {
            seq,
            upserts,
            removed: Vec::new(),
            focus: None,
            actions: Some(vec![verb()]),
            more: false,
        })
    }

    fn snapshot_of(f: &PapPageFrame) -> &PapSnapshotFrame {
        match f {
            PapPageFrame::Snapshot(s) => s,
            other => panic!("not a snapshot: {other:?}"),
        }
    }

    fn diff_of(f: &PapPageFrame) -> &PapDiffFrame {
        match f {
            PapPageFrame::Diff(d) => d,
            other => panic!("not a diff: {other:?}"),
        }
    }

    #[test]
    fn shell_snapshots_carry_no_actions_verbs_or_documents() {
        let out = see_only(dock_snapshot());
        let snap = snapshot_of(&out);
        assert_eq!(snap.actions, None);
        assert_eq!(snap.documents, None);
        for n in &snap.nodes {
            assert_eq!(n.actions, None, "node {}", n.id);
        }
        // Everything else is the page's, its places too.
        assert_eq!(snap.nodes[0].bounds, Some(rect(0, 0, 1440, 96)));
        assert_eq!(snap.nodes[1].name.as_deref(), Some("Files"));
        assert_eq!(snap.nodes[1].bounds, Some(rect(600, 16, 64, 64)));
    }

    #[test]
    fn shell_diffs_carry_no_actions() {
        let mut files = node(2);
        files.actions = Some(vec![1]);
        files.bounds = Some(rect(1, 2, 3, 4));
        let out = see_only(diff(2, vec![files]));
        let d = diff_of(&out);
        assert_eq!(d.actions, None);
        let mut bare = node(2);
        bare.bounds = Some(rect(1, 2, 3, 4));
        assert_eq!(d.upserts, [bare]);
    }

    #[test]
    fn other_frames_pass() {
        let settle = PapPageFrame::Settle(PapSettleFrame { seq: 2, busy: true });
        assert_eq!(see_only(settle.clone()), settle);
    }
}
