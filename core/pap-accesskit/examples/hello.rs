//! What a reader sees of an AccessKit app: a small window that a timer
//! changes, printed as PAP outline lines. No window is opened.
//!
//!     cargo run -p pap-accesskit --example hello [steps] [ms between them]

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use accesskit::{
    Action, ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, Role, TreeId, TreeInfo,
    TreeUpdate,
};
use pap_accesskit::{Carry, Delivery, Provider, Transport};
use pap_schema::{MAX_PART_BYTES, decode_frame, pb};
use pap_tree::{Mirror, Refs, Shape, compact_outline, outline_diff};

const WINDOW: NodeId = NodeId(0);
const CLOCK: NodeId = NodeId(1);
const NOTE: NodeId = NodeId(2);
const SAVE: NodeId = NodeId(3);
const SAVED: NodeId = NodeId(4);

/// The reader's end: what the helper does with a ring.
#[derive(Default)]
struct Reader {
    mirror: Mirror,
    bytes: usize,
}

#[derive(Default, Clone)]
struct Wire(Rc<RefCell<Reader>>);

impl Transport for Wire {
    fn send(&mut self, frame: Vec<u8>, _: Carry) -> Delivery {
        let mut r = self.0.borrow_mut();
        r.bytes += frame.len();
        let frame = decode_frame(&frame, MAX_PART_BYTES).expect("a frame that reads");
        r.mirror.apply(&frame).expect("a frame that applies");
        Delivery::Taken
    }
}

/// The app: a note that types itself, and a Save button.
#[derive(Default)]
struct App {
    step: usize,
    saved: bool,
}

impl App {
    /// The whole window every time, as many toolkits send it.
    fn tree(&self) -> TreeUpdate {
        let typed: String = "வணக்கம் 👋 hello".chars().take(self.step).collect();
        let mut children = vec![CLOCK, NOTE, SAVE];

        let mut clock = Node::new(Role::Label);
        clock.set_value(format!("{} s", self.step / 4));
        let mut note = Node::new(Role::TextInput);
        note.set_label("Note");
        note.set_author_id("note");
        note.add_action(Action::SetValue);
        let mut save = Node::new(Role::Button);
        save.set_label("Save");
        save.set_author_id("save");
        save.add_action(Action::Click);
        if typed.is_empty() {
            save.set_disabled();
        }
        note.set_value(typed);
        let mut nodes = vec![(CLOCK, clock), (NOTE, note), (SAVE, save)];
        if self.saved {
            let mut saved = Node::new(Role::Status);
            saved.set_label("Saved");
            nodes.push((SAVED, saved));
            children.push(SAVED);
        }
        let mut window = Node::new(Role::Window);
        window.set_label("Hello");
        window.set_children(children);
        nodes.push((WINDOW, window));
        TreeUpdate {
            nodes,
            tree: Some(TreeInfo::new(WINDOW)),
            tree_id: TreeId::ROOT,
            focus: NOTE,
        }
    }
}

impl ActivationHandler for App {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        Some(self.tree())
    }
}

impl ActionHandler for App {
    fn do_action(&mut self, request: ActionRequest) {
        println!(
            "  the app is asked: {:?} {:?}",
            request.action, request.target_node
        );
        self.saved |= request.target_node == SAVE && request.action == Action::Click;
    }
}

fn main() {
    let mut args = std::env::args().skip(1).map(|a| a.parse::<u64>().ok());
    let steps = args.next().flatten().unwrap_or(16);
    let wait = Duration::from_millis(args.next().flatten().unwrap_or(250));

    let mut app = App::default();
    let reader = Wire::default();
    let mut provider = Provider::new(reader.clone());
    let mut before = Mirror::new();
    let mut show = |what: &str| {
        let mut r = reader.0.borrow_mut();
        let refs = Refs::new(&r.mirror);
        println!("{what}: {} bytes", std::mem::take(&mut r.bytes));
        if before.is_empty() {
            println!("{}", compact_outline(&r.mirror, &Shape::default(), &refs));
        } else {
            println!(
                "{}",
                outline_diff(&before, &r.mirror, &refs, &Shape::default())
            );
        }
        before = r.mirror.clone();
    };

    provider.activate(&mut app).expect("a good tree");
    show("first");
    for step in 1..=steps {
        std::thread::sleep(wait);
        app.step += 1;
        provider
            .update_if_active(|| app.tree())
            .expect("a good tree");
        show(&format!("step {step}"));
    }

    // The reader presses Save by name.
    let save = {
        let r = reader.0.borrow();
        Refs::new(&r.mirror).resolve("save")
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let press = pb::Invoke {
        request_id: 1,
        node: save,
        action: 1,
        deadline_unix_ms: now + 2_000,
        ..pb::Invoke::default()
    };
    provider.invoke(&press, now, &mut app);
    // The answer goes with the update that shows the press.
    provider
        .update_if_active(|| app.tree())
        .expect("a good tree");
    show("press [save]");
}
