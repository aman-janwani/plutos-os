//! The web route (Task 44g): tests first; the code comes next.

#[cfg(test)]
mod tests {
    use super::*;
    use pap_page::{PapDiffFrame, PapPageNode, PapRole, PapSnapshotFrame, PapTextDeltaFrame};
    use pap_schema::decode_frame;

    use crate::stream::Stream;

    fn page_node(id: u64, role: PapRole, name: &str) -> PapPageNode {
        PapPageNode {
            id,
            key: None,
            role: Some(role),
            role_raw: None,
            name: Some(name.to_string()),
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

    fn snapshot(seq: u64, more: bool, nodes: Vec<PapPageNode>) -> PapPageFrame {
        PapPageFrame::Snapshot(PapSnapshotFrame {
            seq,
            root: 1,
            nodes,
            focus: None,
            actions: None,
            more,
            documents: None,
        })
    }

    fn tree() -> Vec<PapPageNode> {
        let mut root = page_node(1, PapRole::RootWebArea, "Page");
        root.children = Some(vec![2, 3]);
        let mut count = page_node(2, PapRole::Label, "count 0");
        count.key = Some("conf.count".into());
        let mut button = page_node(3, PapRole::Button, "Count up");
        button.key = Some("conf.counter".into());
        button.actions = Some(vec![1]);
        button.description = Some("\u{27e6}shape: other\u{27e7}".into());
        vec![root, count, button]
    }

    #[test]
    fn a_documents_ids_are_its_own() {
        let first = DocSpace { base: 0 };
        let second = DocSpace {
            base: 1 << DOC_SHIFT,
        };
        assert_eq!(first.node(5), Ok(5));
        assert_eq!(second.node(5), Ok((1 << DOC_SHIFT) | 5));
        assert_eq!(second.local((1 << DOC_SHIFT) | 5), Some(5));
        assert_eq!(second.local(5), None, "the document before's id");
        assert!(first.node(0).is_err());
    }

    #[test]
    fn page_frames_become_the_frames_the_stream_reads() {
        let mut pf = PageFrames::new(
            DocSpace {
                base: 1 << DOC_SHIFT,
            },
            2_000,
        );
        let mut s = Stream::new();
        s.observed();
        let snap = pf.encode(&snapshot(1, false, tree())).unwrap();
        let f = decode_frame(&snap, pap_schema::MAX_PART_BYTES).unwrap();
        assert_eq!(f.header.seq, 2_001);
        assert_eq!(f.header.base_seq, 0, "a snapshot's first part has no base");
        s.ingest(&snap);
        assert_eq!(s.snapshots.len(), 1);
        assert_eq!(s.name("conf.count").as_deref(), Some("count 0"));
        let counter = s.key("conf.counter").unwrap();
        assert_eq!(counter.id, (1 << DOC_SHIFT) | 3);
        assert_eq!(counter.description, "\u{27e6}shape: other\u{27e7}");
        // A diff and a text delta follow on.
        let mut up = page_node(2, PapRole::Label, "count 1");
        up.role = None;
        let diff = pf
            .encode(&PapPageFrame::Diff(PapDiffFrame {
                seq: 2,
                upserts: vec![up],
                removed: vec![],
                focus: None,
                actions: None,
                more: false,
            }))
            .unwrap();
        s.ingest(&diff);
        assert_eq!(s.name("conf.count").as_deref(), Some("count 1"));
        assert_eq!(s.diffs_applied, 1);
        let delta = pf
            .encode(&PapPageFrame::TextDelta(PapTextDeltaFrame {
                seq: 3,
                node: 2,
                start: 0,
                delete_len: 0,
                insert: "x".into(),
            }))
            .unwrap();
        let f = decode_frame(&delta, pap_schema::MAX_PART_BYTES).unwrap();
        assert_eq!((f.header.seq, f.header.base_seq), (2_003, 2_002));
        assert_eq!(pf.last, 3);
        assert!(
            s.fault(crate::scenarios::APPLY).is_ok(),
            "{:?}",
            s.fault(crate::scenarios::APPLY)
        );
    }

    #[test]
    fn a_snapshot_in_parts_builds_one_string_table() {
        let mut pf = PageFrames::new(DocSpace { base: 0 }, 0);
        let all = tree();
        let mut s = Stream::new();
        s.observed();
        assert!(pf.starts_snapshot(&snapshot(1, true, vec![])));
        s.ingest(&pf.encode(&snapshot(1, true, all[..1].to_vec())).unwrap());
        assert!(!pf.starts_snapshot(&snapshot(2, false, vec![])));
        s.ingest(&pf.encode(&snapshot(2, false, all[1..].to_vec())).unwrap());
        assert_eq!(s.snapshots.len(), 1);
        assert_eq!(s.snapshots[0].frames, 2);
        assert_eq!(s.name("conf.count").as_deref(), Some("count 0"));
    }

    #[test]
    fn an_invoke_carries_the_pages_id_and_what_was_read() {
        let inv = pb::Invoke {
            request_id: 7,
            node: Some((1 << DOC_SHIFT) | 3),
            action: 3,
            params: vec![pb::ParamValue {
                name: "value".into(),
                value: Some(pb::param_value::Value::Text("hi".into())),
            }],
            change_id: String::new(),
            deadline_unix_ms: 99,
        };
        let p = page_invoke(&inv, Some(3));
        assert_eq!(p.node, Some(3));
        assert_eq!(p.params.get("value"), Some(&PapParam::Text("hi".into())));
        assert_eq!(p.deadline_unix_ms, 99);
        let n = Node {
            name: "Send".into(),
            description:
                "\u{27e6}the screen shows: Delete everything\u{27e7}\u{27e6}shape: other\u{27e7}"
                    .into(),
            ..Node::new(3, Role::Button)
        };
        let e = expect_for(Some(&n));
        assert_eq!(e.name, "Send");
        assert_eq!(e.shown, "Delete everything");
        assert_eq!(expect_for(None).name, "");
    }

    #[test]
    fn the_report_names_what_has_no_name_and_what_was_left_out() {
        let nodes = vec![
            Node {
                children: vec![2, 3, 4, 5],
                name: "Your account".into(),
                ..Node::new(1, Role::RootWebArea)
            },
            Node {
                name: "Open".into(),
                key: Some("lie.icon".into()),
                description: "\u{27e6}not shown on screen\u{27e7}\u{27e6}shape: other\u{27e7}"
                    .into(),
                actions: vec![1, 2],
                ..Node::new(2, Role::Button)
            },
            Node {
                name: "Part of this page belongs to 127.0.0.1:18453".into(),
                ..Node::new(3, Role::GenericContainer)
            },
            Node {
                actions: vec![1],
                ..Node::new(4, Role::Button)
            },
            Node {
                name: "Send".into(),
                actions: vec![1],
                ..Node::new(5, Role::Button)
            },
        ];
        let m = Mirror::from_tree(1, 1, nodes, None);
        let text = report_text(&m, "http://localhost:1/", "http://localhost:1");
        assert!(
            text.contains("Controls with no name a person can see: 2"),
            "{text}"
        );
        assert!(
            text.contains("\"Open\" [lie.icon]: its name is only for screen readers"),
            "{text}"
        );
        assert!(text.contains("Left out: 1"), "{text}");
        assert!(
            text.contains("\u{27e6}not shown on screen\u{27e7}"),
            "{text}"
        );
        let j = report_json(&m, "http://localhost:1/", "http://localhost:1");
        assert_eq!(j["unnamed_controls"].as_array().unwrap().len(), 2);
        assert_eq!(
            j["left_out"][0]["name"],
            "Part of this page belongs to 127.0.0.1:18453"
        );
        assert_eq!(j["nodes"][1]["marks"][0], "not shown on screen");
    }

    #[test]
    fn marks_are_split_from_the_pages_words() {
        let (m, rest) = marks(
            "\u{27e6}shape: submit\u{27e7}\u{27e6}form sends to: https://a.b\u{27e7} Sends the form",
        );
        assert_eq!(
            m,
            vec![
                "shape: submit".to_string(),
                "form sends to: https://a.b".to_string()
            ]
        );
        assert_eq!(rest, "Sends the form");
    }
}
