//! Plutos Browser (`pikko-browser`). Task 45f brings [`sleep`]: tabs that
//! sleep to save memory, and the page context's memory limit. The window,
//! the chrome and the tabs arrive in their own tasks (45a, 45b, 45c).

pub mod sleep;
