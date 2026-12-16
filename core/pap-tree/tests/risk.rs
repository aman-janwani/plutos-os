//! Plutos's own reading of a named action's risk (Task 17), shared by
//! agentd's judgment and the helper's check before it asks the app.

use pap_tree::{Risk, plutos_risk, wire_text};

#[test]
fn the_highest_word_wins_and_none_is_read() {
    assert_eq!(plutos_risk("notes.new", "New note", "New"), Risk::Read);
    assert_eq!(plutos_risk("mail.send", "Save", ""), Risk::Send);
    assert_eq!(plutos_risk("press", "", "Remove row"), Risk::Delete);
    assert_eq!(plutos_risk("press", "Pay and send", ""), Risk::Spend);
    assert_eq!(plutos_risk("shop.place_order", "", ""), Risk::Spend);
    assert_eq!(
        plutos_risk("press", "", "Sender"),
        Risk::Read,
        "whole words"
    );
    assert_eq!(plutos_risk("press", "", "SEND"), Risk::Send, "any case");
}

#[test]
fn camel_case_ids_are_split_into_words() {
    assert_eq!(plutos_risk("mail.sendNow", "", ""), Risk::Send);
    assert_eq!(plutos_risk("cart.placeOrder", "", ""), Risk::Spend);
    assert_eq!(plutos_risk("HTTPSend", "", ""), Risk::Send);
    assert_eq!(plutos_risk("files.trashAll", "", ""), Risk::Delete);
    assert_eq!(
        plutos_risk("doc.resend2", "", ""),
        Risk::Read,
        "resend isn't send"
    );
    assert_eq!(plutos_risk("SenderList", "", ""), Risk::Read);
}

#[test]
fn replying_forwarding_sharing_uploading_and_inviting_send() {
    for w in [
        "mail.reply",
        "mail.forward",
        "doc.shareLink",
        "files.upload",
        "class.invite",
    ] {
        assert_eq!(plutos_risk(w, "", ""), Risk::Send, "{w}");
    }
    assert_eq!(plutos_risk("press", "", "Reply all"), Risk::Send);
}

#[test]
fn risk_is_written_in_small_words() {
    assert_eq!(serde_json::to_string(&Risk::Send).unwrap(), "\"send\"");
    let r: Risk = serde_json::from_str("\"spend\"").unwrap();
    assert_eq!(r, Risk::Spend);
}

#[test]
fn a_windows_title_never_counts_but_every_other_name_does() {
    use pap_tree::{Node, Role, risk_name};
    let named = |id, role, name: &str| Node {
        name: name.into(),
        ..Node::new(id, role)
    };
    let desktop = named(1, Role::Desktop, "");
    let window = named(2, Role::Window, "Send money - Bank");
    let button = named(3, Role::Button, "Send");
    let inner = named(4, Role::Window, "Send");
    let pane = named(5, Role::Pane, "Send");
    // The window under the desktop: its name is its title.
    assert_eq!(risk_name(&[&desktop, &window]), "");
    // Anything in it, a window-like node inside included, is its own name.
    assert_eq!(risk_name(&[&desktop, &window, &button]), "Send");
    assert_eq!(risk_name(&[&desktop, &window, &inner]), "Send");
    // A pane under the desktop isn't a window.
    assert_eq!(risk_name(&[&desktop, &pane]), "Send");
    assert_eq!(risk_name(&[]), "");
}

/// Words are read as the wire carries them (cut at `MAX_STRING_BYTES`), so
/// agentd (strings off the wire) and the helper (the apps' own) read the
/// same: a label that differs only past the cut reads the same.
#[test]
fn words_are_read_as_the_wire_cuts_them() {
    let max = pap_schema::MAX_STRING_BYTES;
    // Cut just inside "Sender": what is left ends in "Send".
    let long = format!("{} Sender", "a".repeat(max - 5));
    let cut = wire_text(&long);
    assert_eq!(cut.len(), max);
    assert!(cut.ends_with(" Send"));
    assert_eq!(plutos_risk("doc.outline", &long, ""), Risk::Send);
    assert_eq!(
        plutos_risk("doc.outline", &long, ""),
        plutos_risk("doc.outline", cut, "")
    );
    assert_eq!(plutos_risk("press", "", &long), Risk::Send, "names too");
    // Short strings are as they are; a cut never splits a character.
    assert_eq!(wire_text("Save"), "Save");
    let wide = "é".repeat(max);
    assert!(wire_text(&wide).len() <= max);
    assert!(wire_text(&wide).chars().all(|c| c == 'é'));
}
