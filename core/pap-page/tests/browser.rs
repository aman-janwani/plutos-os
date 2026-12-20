//! The browser add-on's messages to and from the helper (Task 44c), and the
//! expectation an invoke on an outside page carries.

use pap_page::browser::{
    FromBrowser, InvokeExpect, MAX_FROM_BROWSER_BYTES, MAX_URL_BYTES, ToBrowser, UNCHECKABLE,
    decode_from_browser, decode_to_browser, expect_from_node, wire,
};
use serde_json::{Value, json};

fn bytes(v: Value) -> Vec<u8> {
    serde_json::to_vec(&v).unwrap()
}

fn snapshot() -> Value {
    json!({"kind": "snapshot", "seq": 1, "root": 1, "more": false,
           "nodes": [{"id": 1, "role": "Button", "name": "Send"}]})
}

#[test]
fn expect_is_read_off_the_node_as_the_page_reads_it() {
    // outside.ts's expectFromNode, case for case.
    let e = |name: &str, desc: &str| expect_from_node(name, desc);
    assert_eq!(
        e("Send", ""),
        InvokeExpect {
            name: "Send".into(),
            shown: "Send".into(),
            address: String::new(),
            method: String::new(),
            target: String::new(),
        }
    );
    let desc = "\u{27e6}the screen shows: Pay now\u{27e7} \u{27e6}form sends to: https://shop.example.com/pay\u{27e7} \u{27e6}method: post\u{27e7} \u{27e6}opens in: _blank\u{27e7} Pay for your order";
    assert_eq!(
        e("Checkout", desc),
        InvokeExpect {
            name: "Checkout".into(),
            shown: "Pay now".into(),
            address: "https://shop.example.com/pay".into(),
            method: "post".into(),
            target: "_blank".into(),
        }
    );
    // A link's own address wins over a form's.
    let both = "\u{27e6}goes to: https://a.example.com/\u{27e7}\u{27e6}form sends to: https://b.example.com/\u{27e7}";
    assert_eq!(e("Go", both).address, "https://a.example.com/");
    // No words on screen: shown is "".
    assert_eq!(e("Close", "\u{27e6}not shown on screen\u{27e7}").shown, "");
    // An address that can't be compared.
    let unc =
        "\u{27e6}address can't be checked\u{27e7}\u{27e6}goes to: https://a.example.com/\u{27e7}";
    assert_eq!(e("Go", unc).address, UNCHECKABLE);
    // A mark the description never closes is no mark.
    assert_eq!(
        e("Go", "\u{27e6}goes to: https://a.example.com/").address,
        ""
    );
}

#[test]
fn messages_from_the_browser_are_held_to_their_shape() {
    let doc = json!({"type": "doc", "doc": 1, "window": 3, "url": "https://mail.example.com/", "front": true, "zoom": 1.5, "scale": 2});
    assert!(matches!(
        decode_from_browser(&bytes(doc.clone())),
        Ok(FromBrowser::Doc {
            doc: 1,
            window: 3,
            front: true,
            ..
        })
    ));
    let frame = json!({"type": "frame", "doc": 1, "frame": snapshot()});
    assert!(matches!(
        decode_from_browser(&bytes(frame)),
        Ok(FromBrowser::Frame { doc: 1, .. })
    ));
    let bad = [
        // An unknown field, at the top or in the frame.
        json!({"type": "doc", "doc": 1, "window": 3, "url": "https://a.example.com/", "front": true, "zoom": 1.5, "scale": 2, "site": "https://b.example.com"}),
        json!({"type": "frame", "doc": 1, "frame": {"kind": "snapshot", "seq": 1, "root": 1, "more": false,
               "nodes": [{"id": 1, "site": "https://b.example.com"}]}}),
        // A frame PAP's limits refuse.
        json!({"type": "frame", "doc": 1, "frame": {"kind": "snapshot", "seq": 0, "root": 1, "more": false, "nodes": []}}),
        // No document 0, and an address too long.
        json!({"type": "gone", "doc": 0}),
        json!({"type": "doc", "doc": 1, "window": 3, "url": "x".repeat(MAX_URL_BYTES + 1), "front": true, "zoom": 1.5, "scale": 2}),
        json!({"type": "hello"}),
    ];
    for b in bad {
        assert!(decode_from_browser(&bytes(b.clone())).is_err(), "{b}");
    }
    assert!(decode_from_browser(&vec![b' '; MAX_FROM_BROWSER_BYTES + 1]).is_err());
}

#[test]
fn messages_to_the_browser_go_as_the_host_reads_them() {
    let msgs = [
        ToBrowser::Observe {
            sites: vec!["https://mail.example.com".into()],
        },
        ToBrowser::Stop,
        ToBrowser::Snapshot { doc: 4 },
    ];
    for m in msgs {
        let w = wire(&m).unwrap();
        let len = u32::from_le_bytes(w[..4].try_into().unwrap()) as usize;
        assert_eq!(len, w.len() - 4);
        assert_eq!(decode_to_browser(&w[4..]).unwrap(), m);
    }
    assert_eq!(
        serde_json::to_value(ToBrowser::Stop).unwrap(),
        json!({"type": "stop"})
    );
    let inv = json!({"type": "invoke", "doc": 2,
        "invoke": {"requestId": 7, "node": 3, "action": 1, "params": {}, "deadlineUnixMs": "99"},
        "expect": {"name": "Send", "shown": "Send", "address": "", "method": "", "target": ""}});
    assert!(matches!(
        decode_to_browser(&bytes(inv)),
        Ok(ToBrowser::Invoke { doc: 2, .. })
    ));
    let no_expect = json!({"type": "invoke", "doc": 2,
        "invoke": {"requestId": 7, "node": 3, "action": 1, "params": {}, "deadlineUnixMs": "99"}});
    assert!(
        decode_to_browser(&bytes(json!({"type": "snapshot", "doc": 0}))).is_err(),
        "no document 0"
    );
    assert!(
        decode_to_browser(&bytes(no_expect)).is_err(),
        "an invoke always carries what was judged"
    );
}
