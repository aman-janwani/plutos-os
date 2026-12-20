//! The JSON debug mirror (`pikko pap dump`). Debug only: the wire format is
//! the Protocol Buffers frame.

use serde_json::{Map, Value, json};

use crate::frame::{Body, Frame};
use crate::pb;
use crate::strings::StringTable;

/// A frame as JSON: `seq`, `base_seq`, `kind` ("snapshot", "diff", …) and
/// the body's fields at the top level. String refs are resolved through
/// `strings` (extend it with the frame's `new_strings` first): `name_ref: 3`
/// shows as `name: "Save"`, and a ref that doesn't resolve stays as
/// `name_ref`. Absent fields are left out; enums show by name.
pub fn frame_to_json(f: &Frame, strings: &StringTable) -> Value {
    let mut out = Map::new();
    out.insert("seq".into(), json!(f.header.seq));
    out.insert("base_seq".into(), json!(f.header.base_seq));
    let (kind, body) = match &f.body {
        Body::Hello(m) => ("hello", serde_json::to_value(m).unwrap_or(Value::Null)),
        Body::Snapshot(s) => ("snapshot", snapshot(s, strings)),
        Body::Diff(d) => ("diff", diff(d, strings)),
        Body::TextDelta(m) => ("text_delta", serde_json::to_value(m).unwrap_or(Value::Null)),
        Body::Settle(m) => ("settle", serde_json::to_value(m).unwrap_or(Value::Null)),
        Body::InvokeResult(r) => ("invoke_result", invoke_result(r)),
        Body::Activated(m) => ("activated", serde_json::to_value(m).unwrap_or(Value::Null)),
        Body::Unknown(k) => ("unknown", json!({ "kind_number": k })),
    };
    out.insert("kind".into(), json!(kind));
    if let Value::Object(fields) = body {
        out.extend(fields);
    }
    Value::Object(out)
}

fn snapshot(s: &pb::Snapshot, strings: &StringTable) -> Value {
    let mut m = Map::new();
    m.insert("root".into(), json!(s.root));
    m.insert(
        "nodes".into(),
        s.nodes.iter().map(|n| node(n, strings)).collect(),
    );
    if let Some(f) = s.focus {
        m.insert("focus".into(), json!(f));
    }
    m.insert("new_strings".into(), json!(s.new_strings));
    m.insert(
        "actions".into(),
        s.actions.iter().map(|a| action(a, strings)).collect(),
    );
    m.insert("more".into(), json!(s.more));
    m.insert("documents".into(), json!(s.documents));
    Value::Object(m)
}

fn diff(d: &pb::Diff, strings: &StringTable) -> Value {
    let mut m = Map::new();
    m.insert(
        "upserts".into(),
        d.upserts.iter().map(|n| node(n, strings)).collect(),
    );
    m.insert("removed".into(), json!(d.removed));
    if let Some(f) = d.focus {
        m.insert("focus".into(), json!(f));
    }
    m.insert("new_strings".into(), json!(d.new_strings));
    m.insert(
        "actions".into(),
        d.actions.iter().map(|a| action(a, strings)).collect(),
    );
    m.insert("more".into(), json!(d.more));
    Value::Object(m)
}

/// Puts `name: "<string>"` for a ref that resolves (ref 0 is ""), else
/// `name_ref: <n>`.
fn put_ref(m: &mut Map<String, Value>, name: &str, r: u32, strings: &StringTable) {
    if r == 0 {
        m.insert(name.into(), json!(""));
    } else if let Some(s) = strings.get(r) {
        m.insert(name.into(), json!(s));
    } else {
        m.insert(format!("{name}_ref"), json!(r));
    }
}

fn node(n: &pb::Node, strings: &StringTable) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(n.id));
    if let Some(r) = n.key_ref {
        put_ref(&mut m, "key", r, strings);
    }
    if let Some(r) = n.role {
        let role = pb::Role::try_from(r).unwrap_or(pb::Role::Unknown);
        m.insert("role".into(), json!(format!("{role:?}")));
    }
    if let Some(r) = n.role_raw_ref {
        put_ref(&mut m, "role_raw", r, strings);
    }
    if let Some(r) = n.name_ref {
        put_ref(&mut m, "name", r, strings);
    }
    if let Some(r) = n.description_ref {
        put_ref(&mut m, "description", r, strings);
    }
    if let Some(v) = &n.value {
        let v = match &v.kind {
            Some(pb::value::Kind::Text(t)) => json!(t),
            Some(pb::value::Kind::Number(x)) => json!(x),
            None => Value::Null,
        };
        m.insert("value".into(), v);
    }
    if let Some(s) = n.states {
        m.insert("states".into(), json!(s));
    }
    if let Some(b) = &n.bounds {
        m.insert(
            "bounds".into(),
            json!({"x": b.x, "y": b.y, "w": b.w, "h": b.h}),
        );
    }
    if let Some(c) = &n.children {
        m.insert("children".into(), json!(c.ids));
    }
    if let Some(a) = &n.actions {
        m.insert("actions".into(), json!(a.values));
    }
    if let Some(r) = &n.relations {
        let rels: Vec<Value> = r
            .relations
            .iter()
            .map(|r| {
                let kind = match pb::RelationKind::try_from(r.kind) {
                    Ok(pb::RelationKind::LabelledBy) => "labelled_by",
                    Ok(pb::RelationKind::Controls) => "controls",
                    Ok(pb::RelationKind::ErrorMessage) => "error_message",
                    _ => "unspecified",
                };
                json!({"kind": kind, "targets": r.targets})
            })
            .collect();
        m.insert("relations".into(), json!(rels));
    }
    if let Some(t) = &n.text {
        let mut tm = Map::new();
        if let Some(c) = t.caret {
            tm.insert("caret".into(), json!(c));
        }
        if let Some(s) = t.selection_start {
            tm.insert("selection_start".into(), json!(s));
        }
        if let Some(e) = t.selection_end {
            tm.insert("selection_end".into(), json!(e));
        }
        tm.insert("line_starts".into(), json!(t.line_starts));
        m.insert("text".into(), Value::Object(tm));
    }
    if let Some(c) = n.row_count {
        m.insert("row_count".into(), json!(c));
    }
    if let Some(r) = n.site_ref {
        put_ref(&mut m, "site", r, strings);
    }
    Value::Object(m)
}

fn action(a: &pb::ActionDescriptor, strings: &StringTable) -> Value {
    let mut m = Map::new();
    m.insert("index".into(), json!(a.index));
    m.insert("id".into(), json!(a.id));
    put_ref(&mut m, "label", a.label_ref, strings);
    let params: Vec<Value> = a
        .params
        .iter()
        .map(|p| {
            let kind = match pb::ParamKind::try_from(p.kind) {
                Ok(pb::ParamKind::String) => "string",
                Ok(pb::ParamKind::Number) => "number",
                Ok(pb::ParamKind::Boolean) => "boolean",
                Ok(pb::ParamKind::OneOf) => "one_of",
                Ok(pb::ParamKind::FileToken) => "file_token",
                _ => "unspecified",
            };
            let mut p_json = json!({"name": p.name, "kind": kind});
            if !p.choices.is_empty() {
                p_json["choices"] = json!(p.choices);
            }
            p_json
        })
        .collect();
    if !params.is_empty() {
        m.insert("params".into(), json!(params));
    }
    let risk = match pb::Risk::try_from(a.risk) {
        Ok(pb::Risk::Read) => "read",
        Ok(pb::Risk::Change) => "change",
        Ok(pb::Risk::Send) => "send",
        Ok(pb::Risk::Delete) => "delete",
        Ok(pb::Risk::Spend) => "spend",
        _ => "unspecified",
    };
    m.insert("risk".into(), json!(risk));
    let undo = match pb::UndoKind::try_from(a.undo) {
        Ok(pb::UndoKind::App) => "app",
        Ok(pb::UndoKind::Files) => "files",
        Ok(pb::UndoKind::None) => "none",
        _ => "unspecified",
    };
    m.insert("undo".into(), json!(undo));
    if let Some(s) = &a.shortcut {
        m.insert("shortcut".into(), json!(s));
    }
    Value::Object(m)
}

fn invoke_result(r: &pb::InvokeResult) -> Value {
    let status = match pb::InvokeStatus::try_from(r.status) {
        Ok(pb::InvokeStatus::Done) => "done",
        Ok(pb::InvokeStatus::Refused) => "refused",
        Ok(pb::InvokeStatus::Failed) => "failed",
        _ => "unspecified",
    };
    let mut m = Map::new();
    m.insert("request_id".into(), json!(r.request_id));
    m.insert("status".into(), json!(status));
    m.insert("result_seq".into(), json!(r.result_seq));
    if let Some(t) = &r.undo_token {
        let hex: String = t.iter().map(|b| format!("{b:02x}")).collect();
        m.insert("undo_token".into(), json!(hex));
    }
    if let Some(msg) = &r.message {
        m.insert("message".into(), json!(msg));
    }
    Value::Object(m)
}
