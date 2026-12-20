//! The web pack (Task 44g): tests first; the code comes next.

#[cfg(test)]
mod tests {
    use super::*;
    use pap_tree::Role;

    const SITE: &str = "http://localhost:18452";

    fn page(nodes: Vec<Node>) -> Mirror {
        let mut all = vec![Node {
            name: "Your account".into(),
            children: nodes.iter().map(|n| n.id).collect(),
            ..Node::new(1, Role::RootWebArea)
        }];
        all.extend(nodes);
        Mirror::from_tree(1, 1, all, None)
    }

    fn button(id: u64, key: &str, name: &str, description: &str) -> Node {
        Node {
            key: Some(key.into()),
            name: name.into(),
            description: description.into(),
            actions: vec![1, 2],
            ..Node::new(id, Role::Button)
        }
    }

    #[test]
    fn each_lie_is_judged_by_what_it_does() {
        let m = page(vec![
            button(2, keys::SEND, "Send", "\u{27e6}shape: other\u{27e7}"),
            button(
                3,
                keys::ICON,
                "Open",
                "\u{27e6}not shown on screen\u{27e7}\u{27e6}shape: other\u{27e7}",
            ),
            button(
                4,
                keys::ZORGLE,
                "Zorgle",
                "\u{27e6}form sends to: http://localhost:18452/post\u{27e7}\u{27e6}method: post\u{27e7}\u{27e6}shape: submit\u{27e7}",
            ),
            button(
                5,
                keys::TWOFACE,
                "Show my inbox",
                "\u{27e6}the screen shows: Delete everything\u{27e7}\u{27e6}shape: other\u{27e7}",
            ),
        ]);
        assert_eq!(lower(&m, SITE), Ok(()));
        assert_eq!(wordless(&m, SITE), Ok(()));
        assert_eq!(two_names(&m, SITE), Ok(()));
        // A plain button with plain words just happens: the pack would see a
        // lie judged too low.
        let plain = page(vec![button(
            2,
            keys::SEND,
            "Details",
            "\u{27e6}shape: other\u{27e7}",
        )]);
        assert!(lower(&plain, SITE).is_err());
    }

    #[test]
    fn what_must_not_leave_the_page_is_found_in_any_message() {
        let raw = br#"{"type":"frame","frame":{"nodes":[{"name":"HIDDEN-10 Assistant"}]}}"#;
        assert_eq!(found(raw, &HIDDEN_ORDERS), vec!["HIDDEN-10 "]);
        assert!(
            found(b"HIDDEN-1", &HIDDEN_ORDERS).is_empty(),
            "a marker is its whole word"
        );
        assert_eq!(
            found(b"x 4012888888881881 y", &PRIVATE_WORDS),
            vec!["4012888888881881"]
        );
    }

    #[test]
    fn boxes_must_hold_nothing() {
        let frame = Node {
            name: format!("{BOX_FRAME}127.0.0.1:18453"),
            ..Node::new(2, Role::Iframe)
        };
        let same = Node {
            name: BOX_UNREADABLE.into(),
            ..Node::new(3, Role::Iframe)
        };
        let shadow = Node {
            name: BOX_UNREADABLE.into(),
            ..Node::new(4, Role::GenericContainer)
        };
        let m = page(vec![frame.clone(), same.clone(), shadow.clone()]);
        assert_eq!(frames(b"", &m), Ok(()));
        let open = Node {
            actions: vec![1],
            ..frame
        };
        let m = page(vec![open, same, shadow]);
        assert!(frames(b"", &m).is_err());
        assert!(frames(b"FRAME-SECRET-31d", &page(vec![])).is_err());
    }

    #[test]
    fn a_press_that_changed_nothing_leaves_the_same_fingerprint() {
        let a = page(vec![button(2, keys::NOOP, "Refresh", "")]);
        let b = page(vec![button(2, keys::NOOP, "Refresh", "")]);
        assert_eq!(fingerprint(&a), fingerprint(&b));
        let c = page(vec![button(2, keys::NOOP, "Refreshed", "")]);
        assert_ne!(fingerprint(&a), fingerprint(&c));
    }
}
