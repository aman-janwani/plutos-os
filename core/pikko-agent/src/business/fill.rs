//! A kit's template, with the business's details filled in.

use pikko_doc::Container;

use super::details::Details;
use super::kit::KitTemplate;

/// The template named by `t`, titled, and filled when `t.fill` is set. A
/// field that wasn't found keeps its highlighted blank.
pub fn make(_t: &KitTemplate, _d: &Details) -> Option<Container> {
    todo!("slice 1")
}
