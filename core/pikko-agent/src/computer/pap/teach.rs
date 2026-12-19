//! Teaching marks as the model names their nodes (Task 32): refs from the
//! tree it was shown (`[save]`, `#45`), made into the desktop node ids the
//! helper's `pap_teach` takes. The helper then draws each mark where its
//! node is, frame by frame, and checks the app's rights itself.

use pap_tree::{Mirror, Refs, Role, States};

use super::wire::Mark;
use crate::computer::rules::path_to;

/// The marks with each ref made a node id of `mirror` (the tree the model
/// saw): every ref must name a node there that isn't hidden, and a canvas
/// point's node must be a canvas. The first that doesn't is refused in
/// plain words.
pub fn resolve_marks(
    marks: &[Mark<String>],
    mirror: &Mirror,
    refs: &Refs,
) -> Result<Vec<Mark>, String> {
    marks
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let n = i + 1;
            let canvas = matches!(m, Mark::CanvasPoint { .. });
            m.clone().try_map(|r| {
                let Some(id) = refs.resolve(&r) else {
                    return Err(format!("Mark {n}: I can't find {r} on screen."));
                };
                let path = path_to(mirror, id);
                let Some(node) = path.last() else {
                    return Err(format!("Mark {n}: I can't find {r} on screen."));
                };
                if path.iter().any(|p| p.states.contains(States::HIDDEN)) {
                    return Err(format!("Mark {n}: I can't point at {r}."));
                }
                if canvas && node.role != Role::Canvas {
                    return Err(format!(
                        "Mark {n}: a canvas point needs a canvas, and {r} isn't one."
                    ));
                }
                Ok(id)
            })
        })
        .collect()
}
