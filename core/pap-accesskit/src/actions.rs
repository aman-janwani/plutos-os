//! PAP invokes as AccessKit action requests.
//!
//! Only the standard verbs AccessKit has an action for are offered, and only
//! what is offered runs. An AccessKit custom action has a label and no risk,
//! so it is never offered: nothing would say what it does.

use accesskit::{Action, ActionData, ActionRequest, Node, TreeId};
use pap_schema::pb;
use pap_tree::States;

/// The verbs' indices are PAP's (`ActionDescriptor.index`). `select` (4) and
/// `scroll_by` (8) are missing: AccessKit has no action that only selects,
/// and it scrolls by its own units or to an offset.
pub(crate) const VERBS: [(u32, Action); 7] = [
    (1, Action::Click),
    (2, Action::Focus),
    (SET_VALUE, Action::SetValue),
    (5, Action::Expand),
    (6, Action::Collapse),
    (7, Action::ScrollIntoView),
    (9, Action::ShowContextMenu),
];

pub(crate) const SET_VALUE: u32 = 3;

/// The verbs of a node that `supports` these actions.
pub(crate) fn offered(supports: impl Fn(Action) -> bool) -> impl Iterator<Item = u32> {
    VERBS
        .into_iter()
        .filter(move |&(_, a)| supports(a))
        .map(|(verb, _)| verb)
}

/// The request `inv` comes to on `target`, the node as the reader has it and
/// as the app has it. `Err` says why not, in plain words.
pub(crate) fn request(
    inv: &pb::Invoke,
    target: Option<(&pap_tree::Node, accesskit::NodeId, &Node)>,
) -> Result<ActionRequest, &'static str> {
    if inv.node.is_none() {
        return Err("That needs a place on screen.");
    }
    let (shown, id, node) = target.ok_or("I can't find that on screen.")?;
    let action = VERBS
        .iter()
        .find(|(verb, _)| *verb == inv.action && shown.actions.contains(verb))
        .map(|(_, a)| *a)
        .ok_or("It can't do that.")?;
    if !shown.states.contains(States::ENABLED) {
        return Err("It is switched off now.");
    }
    let data = match (action, inv.params.as_slice()) {
        (Action::SetValue, [p]) if p.name == "value" => Some(value(node, p)?),
        (Action::SetValue, _) => return Err("It needs one value."),
        (_, []) => None,
        _ => return Err("It takes no values."),
    };
    Ok(ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: id,
        data,
    })
}

/// A node with a number as its value gets a number (the helper sends it as
/// text), any other gets text.
fn value(node: &Node, p: &pb::ParamValue) -> Result<ActionData, &'static str> {
    use pb::param_value::Value;
    let wants_number = node.numeric_value().is_some();
    let number = match &p.value {
        Some(Value::Text(t)) if !wants_number => return Ok(ActionData::Value(t.as_str().into())),
        Some(Value::Text(t)) => t.trim().parse().ok(),
        Some(Value::Number(x)) if !wants_number => {
            return Ok(ActionData::Value(x.to_string().into()));
        }
        Some(Value::Number(x)) => Some(*x),
        _ => return Err("It takes text or a number."),
    };
    number
        .filter(|x: &f64| x.is_finite())
        .map(ActionData::NumericValue)
        .ok_or("It needs a number.")
}
