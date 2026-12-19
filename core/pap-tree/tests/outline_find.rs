//! The outline keeps the rows the goal names when a long list is capped
//! (Task 8's list-150: "Select Item 150 in the list").

use pap_tree::*;

fn node(id: u64, role: Role, name: &str) -> Node {
    Node {
        name: name.into(),
        ..Node::new(id, role)
    }
}

/// A window with a 200-row list (rows 1000…1199, "Item 0"…"Item 199").
fn item_list() -> Mirror {
    let ids: Vec<u64> = (1000..1200).collect();
    let mut nodes = vec![
        Node {
            children: vec![2],
            ..node(1, Role::Window, "Practice List")
        },
        Node {
            children: ids.clone(),
            ..node(2, Role::List, "")
        },
    ];
    nodes.extend(
        ids.iter()
            .map(|&id| node(id, Role::ListItem, &format!("Item {}", id - 1000))),
    );
    Mirror::from_tree(1, 1, nodes, None)
}

fn shown(out: &str) -> Vec<String> {
    out.lines()
        .filter_map(|l| l.split_once("list item \"").map(|(_, r)| r))
        .filter_map(|r| r.split_once('"').map(|(n, _)| n.to_string()))
        .collect()
}

#[test]
fn the_row_the_goal_names_stays_in() {
    let m = item_list();
    let find = ["Select Item 150 in the list".to_string()];
    let out = compact_outline_finding(&m, &Shape::default(), &Refs::new(&m), &find);
    let rows = shown(&out);
    assert_eq!(rows.len(), 40, "{out}");
    assert!(rows.contains(&"Item 150".to_string()), "{out}");
    // The rest are the first ones; no neighbours of a named row.
    assert!(rows.contains(&"Item 38".to_string()), "{out}");
    assert!(!rows.contains(&"Item 39".to_string()), "{out}");
    assert!(!rows.contains(&"Item 151".to_string()), "{out}");
    let l: Vec<&str> = out.lines().map(str::trim).collect();
    assert_eq!(l[l.len() - 3], "… 111 more rows in [#2]", "{out}");
    assert_eq!(l[l.len() - 1], "… 49 more rows in [#2]", "{out}");
}

#[test]
fn a_name_counts_only_whole() {
    let m = item_list();
    // Case doesn't matter.
    let find = ["select item 150".to_string()];
    let out = compact_outline_finding(&m, &Shape::default(), &Refs::new(&m), &find);
    let rows = shown(&out);
    assert!(rows.contains(&"Item 150".to_string()), "{out}");
    // "Item 150" inside "Item 1500" is not named, so it stays cut.
    let find = ["Select Item 1500".to_string()];
    let out = compact_outline_finding(&m, &Shape::default(), &Refs::new(&m), &find);
    assert!(!shown(&out).contains(&"Item 150".to_string()), "{out}");
    // No goal: the first 40, as compact_outline.
    let out = compact_outline_finding(&m, &Shape::default(), &Refs::new(&m), &[]);
    assert_eq!(out, compact_outline(&m, &Shape::default(), &Refs::new(&m)));
}

#[test]
fn the_row_the_goal_names_comes_before_the_rows_on_screen() {
    // All 200 rows on screen (an app that never says offscreen): the named
    // row still stays in.
    let ids: Vec<u64> = (1000..1200).collect();
    let mut nodes = vec![
        Node {
            children: vec![2],
            ..node(1, Role::Window, "Practice List")
        },
        Node {
            children: ids.clone(),
            ..node(2, Role::List, "")
        },
    ];
    nodes.extend(ids.iter().map(|&id| Node {
        bounds: Some(RectI {
            x: 0,
            y: (id as i32 - 1000) * 2,
            w: 480,
            h: 2,
        }),
        ..node(id, Role::ListItem, &format!("Item {}", id - 1000))
    }));
    let m = Mirror::from_tree(1, 1, nodes, None);
    let find = ["Select Item 150 in the list".to_string()];
    let out = compact_outline_finding(&m, &Shape::default(), &Refs::new(&m), &find);
    let rows = shown(&out);
    assert_eq!(rows.len(), 40, "{out}");
    assert!(rows.contains(&"Item 150".to_string()), "{out}");
}
