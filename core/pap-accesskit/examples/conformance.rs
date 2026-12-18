//! A small AccessKit app with a Wayland window, whose tree reaches Plutos
//! through `PapAdapter`: the target the PAP conformance app checks
//! (`core/pap-conformance/README.md`, "The target"). Its nodes are AccessKit
//! nodes (keys are AccessKit's author ids); the target's verbs are the app's
//! own verbs (`PapAdapter::set_verbs`), since AccessKit has none. It plays
//! its part as the adapter asks (src/wayland.rs, "The app's part"): its
//! handlers do what they are asked on its own thread, inside
//! `update_if_active`, and when the adapter needs it, its loop takes a turn
//! (an update, then a surface commit).
//!
//!     conformance [APP_ID]
//!
//! It runs until its window is closed or it is stopped.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("conformance: this needs a Wayland desktop (Linux)");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
fn main() {
    if let Err(e) = linux::run() {
        eprintln!("conformance: {e}");
        std::process::exit(1);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs::File;
    use std::io::Write;
    use std::os::fd::{AsFd, FromRawFd, OwnedFd};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
    use std::time::{Duration, Instant};

    use accesskit::{
        Action, ActionHandler, ActionRequest, ActivationHandler, Node, NodeId, Role, TreeId,
        TreeInfo, TreeUpdate,
    };
    use pap_accesskit::{PapAdapter, VerbHandler};
    use pap_schema::pb;
    use pap_tree::{Action as Verb, ParamSpec, Risk, UndoKind};
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_buffer::WlBuffer;
    use wayland_client::protocol::wl_compositor::WlCompositor;
    use wayland_client::protocol::wl_registry;
    use wayland_client::protocol::wl_shm::{self, WlShm};
    use wayland_client::protocol::wl_shm_pool::WlShmPool;
    use wayland_client::protocol::wl_surface::WlSurface;
    use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
    use wayland_protocols::xdg::shell::client::xdg_surface::{self, XdgSurface};
    use wayland_protocols::xdg::shell::client::xdg_toplevel::{self, XdgToplevel};
    use wayland_protocols::xdg::shell::client::xdg_wm_base::{self, XdgWmBase};

    const APP_ID: &str = "org.plutos.PapAccessKitWindow";
    const WIDTH: i32 = 200;
    const HEIGHT: i32 = 150;
    /// What the secure field holds; it must never be in a frame.
    const SECRET: &str = "conformance-secret-7f3a";
    const ROWS: u64 = 40;
    /// Bytes one flood round is counted as (40 rows of about 90).
    const FLOOD_ROUND: f64 = 3600.0;
    const FLOOD_ROUNDS_PER_TURN: u64 = 16;
    const TICK_EVERY: Duration = Duration::from_millis(200);

    /// The app's AccessKit node ids. The item's changes with each
    /// `conf.replace`.
    mod id {
        pub const WINDOW: u64 = 1;
        pub const COUNTER: u64 = 2;
        pub const COUNT: u64 = 3;
        pub const TEXT: u64 = 4;
        pub const SECRET: u64 = 5;
        pub const CUSTOM: u64 = 6;
        pub const LABEL: u64 = 7;
        pub const TICK: u64 = 9;
        pub const STATUS: u64 = 10;
        pub const LONG: u64 = 11;
        pub const ROWS: u64 = 12;
        pub const FIRST_ROW: u64 = 100;
        pub const FIRST_ITEM: u64 = 1000;
    }

    fn lock(app: &Mutex<App>) -> MutexGuard<'_, App> {
        app.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The app's handlers. The adapter calls them on the app's thread, inside
    /// `update_if_active`, so they do what they are asked there and then.
    struct Hand(Arc<Mutex<App>>);

    impl ActionHandler for Hand {
        fn do_action(&mut self, request: ActionRequest) {
            if request.action == Action::Click && request.target_node == NodeId(id::COUNTER) {
                lock(&self.0).count += 1;
            }
        }
    }

    impl VerbHandler for Hand {
        fn do_verb(&mut self, verb: &str, params: &[pb::ParamValue]) {
            lock(&self.0).verb(verb, params);
        }
    }

    /// The tree lives on the app's thread, so a reader that comes gets the
    /// one the adapter keeps.
    struct NoTreeHere;

    impl ActivationHandler for NoTreeHere {
        fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
            None
        }
    }

    struct App {
        count: u64,
        text: String,
        label: String,
        item: u64,
        tick: u64,
        ticking: Option<Instant>,
        status: String,
        rows: Vec<String>,
        /// A flood under way: rounds left, and its token.
        flood: Option<(u64, String)>,
        round: u64,
        long: String,
    }

    fn node(role: Role, key: &str, label: &str) -> Node {
        let mut n = Node::new(role);
        n.set_author_id(key);
        n.set_label(label);
        n
    }

    impl App {
        fn new() -> App {
            App {
                count: 0,
                // Astral and other non-ASCII text, so offsets in code points,
                // UTF-16 units and bytes differ.
                text: "Héllo 😀 wörld".to_string(),
                label: "label A".to_string(),
                item: id::FIRST_ITEM,
                tick: 0,
                ticking: None,
                status: "ready".to_string(),
                rows: (1..=ROWS).map(|i| format!("row {i}")).collect(),
                flood: None,
                round: 0,
                long: (0..6000).map(|i| format!("{i:05} ")).collect(),
            }
        }

        /// The whole tree, every time, as many toolkits send it.
        fn tree(&self) -> TreeUpdate {
            let mut counter = node(Role::Button, "conf.counter", "Count up");
            counter.add_action(Action::Click);
            let count = node(Role::Label, "conf.count", &format!("count {}", self.count));
            let mut text = node(Role::MultilineTextInput, "conf.text", "Text");
            text.set_value(self.text.as_str());
            // AccessKit apps give a password field its value; the adapter
            // never sends it.
            let mut secret = node(Role::PasswordInput, "conf.secret", "Secret");
            secret.set_value(SECRET);
            let mut custom = node(Role::Unknown, "conf.custom", "Marks");
            custom.set_role_description("sparkline");
            let label = node(Role::Label, "conf.label", &self.label);
            let item = node(Role::ListItem, "conf.item", &format!("item {}", self.item));
            let tick = node(Role::Label, "conf.tick", &format!("tick {}", self.tick));
            let status = node(Role::Status, "conf.status", &self.status);
            let mut long = node(Role::MultilineTextInput, "conf.long", "Long");
            long.set_value(self.long.as_str());
            let row_ids: Vec<NodeId> = (0..ROWS).map(|i| NodeId(id::FIRST_ROW + i)).collect();
            let mut rows = node(Role::List, "conf.rows", "Rows");
            rows.set_children(row_ids.clone());

            let mut nodes = vec![
                (NodeId(id::COUNTER), counter),
                (NodeId(id::COUNT), count),
                (NodeId(id::TEXT), text),
                (NodeId(id::SECRET), secret),
                (NodeId(id::CUSTOM), custom),
                (NodeId(id::LABEL), label),
                (NodeId(self.item), item),
                (NodeId(id::TICK), tick),
                (NodeId(id::STATUS), status),
                (NodeId(id::LONG), long),
                (NodeId(id::ROWS), rows),
            ];
            let mut window = Node::new(Role::Window);
            window.set_label("PAP AccessKit");
            window.set_children(nodes.iter().map(|(n, _)| *n).collect::<Vec<_>>());
            nodes.push((NodeId(id::WINDOW), window));
            for (row_id, name) in row_ids.into_iter().zip(&self.rows) {
                let mut row = Node::new(Role::ListItem);
                row.set_label(name.as_str());
                nodes.push((row_id, row));
            }
            TreeUpdate {
                nodes,
                tree: Some(TreeInfo::new(NodeId(id::WINDOW))),
                tree_id: TreeId::ROOT,
                focus: NodeId(id::WINDOW),
            }
        }

        /// Runs one of its verbs.
        fn verb(&mut self, verb: &str, params: &[pb::ParamValue]) {
            use pb::param_value::Value as V;
            let param = |name: &str| {
                params
                    .iter()
                    .find(|p| p.name == name)
                    .and_then(|p| p.value.clone())
            };
            match verb {
                "conf.type" => {
                    if let (Some(V::Text(t)), Some(V::Number(at))) = (param("text"), param("at")) {
                        let at = (at.max(0.0) as usize).min(self.text.chars().count());
                        let byte = self
                            .text
                            .char_indices()
                            .nth(at)
                            .map_or(self.text.len(), |(b, _)| b);
                        self.text.insert_str(byte, &t);
                    }
                }
                "conf.rename" => {
                    if let Some(V::Text(n)) = param("name") {
                        self.label = n;
                    }
                }
                "conf.replace" => self.item += 1,
                "conf.flood" => {
                    if let (Some(V::Number(b)), Some(V::Text(token))) =
                        (param("bytes"), param("token"))
                    {
                        let rounds = (b.max(0.0) / FLOOD_ROUND).ceil().max(1.0) as u64;
                        self.flood = Some((rounds, token));
                    }
                }
                "conf.tick" => {
                    if let Some(V::Flag(on)) = param("on") {
                        self.ticking = on.then(Instant::now);
                    }
                }
                _ => {}
            }
        }

        /// Whether the tick moved on (every TICK_EVERY while it runs).
        fn tick_due(&mut self) -> bool {
            match self.ticking {
                Some(t) if t.elapsed() >= TICK_EVERY => {
                    self.ticking = Some(Instant::now());
                    self.tick += 1;
                    true
                }
                _ => false,
            }
        }

        /// One round of a flood under way: every row renamed. False when
        /// none is under way.
        fn flood_round(&mut self) -> bool {
            let Some((left, token)) = self.flood.take() else {
                return false;
            };
            self.round += 1;
            let round = self.round;
            self.rows = (1..=ROWS)
                .map(|i| format!("row {i} {round:08} {}", "x".repeat(70)))
                .collect();
            if left > 1 {
                self.flood = Some((left - 1, token));
            } else {
                self.status = format!("flooded {token}");
            }
            true
        }
    }

    fn verbs() -> Vec<Verb> {
        let verb = |index: u32, id: &str, label: &str, params: &[(&str, pb::ParamKind)]| Verb {
            index,
            id: id.into(),
            label: label.into(),
            params: params
                .iter()
                .map(|&(name, kind)| ParamSpec {
                    name: name.into(),
                    kind: kind as i32,
                    choices: Vec::new(),
                })
                .collect(),
            risk: Risk::Change,
            undo: UndoKind::None,
            shortcut: None,
        };
        use pb::ParamKind::{Boolean, Number, String as Text};
        vec![
            verb(100, "conf.type", "Type", &[("text", Text), ("at", Number)]),
            verb(101, "conf.rename", "Rename", &[("name", Text)]),
            verb(102, "conf.replace", "Replace the item", &[]),
            verb(
                103,
                "conf.flood",
                "Flood",
                &[("bytes", Number), ("token", Text)],
            ),
            verb(104, "conf.tick", "Tick", &[("on", Boolean)]),
        ]
    }

    #[derive(Default)]
    struct Win {
        configure: Option<u32>,
        closed: bool,
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Win {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    delegate_noop!(Win: ignore WlCompositor);
    delegate_noop!(Win: ignore WlSurface);
    delegate_noop!(Win: ignore WlShm);
    delegate_noop!(Win: ignore WlShmPool);
    delegate_noop!(Win: ignore WlBuffer);

    impl Dispatch<XdgWmBase, ()> for Win {
        fn event(
            _: &mut Self,
            wm: &XdgWmBase,
            event: xdg_wm_base::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_wm_base::Event::Ping { serial } = event {
                wm.pong(serial);
            }
        }
    }

    impl Dispatch<XdgSurface, ()> for Win {
        fn event(
            win: &mut Self,
            _: &XdgSurface,
            event: xdg_surface::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                win.configure = Some(serial);
            }
        }
    }

    impl Dispatch<XdgToplevel, ()> for Win {
        fn event(
            win: &mut Self,
            _: &XdgToplevel,
            event: xdg_toplevel::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_toplevel::Event::Close = event {
                win.closed = true;
            }
        }
    }

    /// A WIDTH x HEIGHT opaque ARGB buffer.
    fn buffer(shm: &WlShm, qh: &QueueHandle<Win>) -> Result<WlBuffer, String> {
        let stride = WIDTH * 4;
        let len = (stride * HEIGHT) as usize;
        // SAFETY: the name is NUL-terminated; the result is checked before
        // it is owned, and owned once.
        let fd = unsafe { libc::memfd_create(c"pap-accesskit-buffer".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(format!("memfd_create: {}", std::io::Error::last_os_error()));
        }
        // SAFETY: a fresh descriptor nothing else owns.
        let mut f = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        f.write_all(&[0xF0u8, 0xF0, 0xF0, 0xFF].repeat(len / 4))
            .map_err(|e| format!("buffer: {e}"))?;
        let pool = shm.create_pool(f.as_fd(), len as i32, qh, ());
        let buf = pool.create_buffer(0, WIDTH, HEIGHT, stride, wl_shm::Format::Argb8888, qh, ());
        pool.destroy();
        Ok(buf)
    }

    fn roundtrip(queue: &mut EventQueue<Win>, win: &mut Win) -> Result<(), String> {
        queue
            .roundtrip(win)
            .map(|_| ())
            .map_err(|e| format!("roundtrip: {e}"))
    }

    pub fn run() -> Result<(), String> {
        let app_id = std::env::args()
            .nth(1)
            .unwrap_or_else(|| APP_ID.to_string());
        let conn = Connection::connect_to_env().map_err(|e| format!("cannot connect: {e}"))?;
        let (globals, mut queue) =
            registry_queue_init::<Win>(&conn).map_err(|e| format!("registry: {e}"))?;
        let qh = queue.handle();
        let no = |what: &str| format!("no {what}");
        let compositor: WlCompositor = globals
            .bind(&qh, 4..=4, ())
            .map_err(|_| no("wl_compositor"))?;
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).map_err(|_| no("wl_shm"))?;
        let wm: XdgWmBase = globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| no("xdg_wm_base"))?;
        let surface = compositor.create_surface(&qh, ());
        let xdg = wm.get_xdg_surface(&surface, &qh, ());
        let top = xdg.get_toplevel(&qh, ());
        top.set_app_id(app_id);
        top.set_title("PAP AccessKit".to_string());

        // The surface has its role: the adapter can make its scene.
        let app = Arc::new(Mutex::new(App::new()));
        let mut adapter = PapAdapter::new(surface.clone(), &conn, NoTreeHere, Hand(app.clone()));
        if !adapter.is_live() {
            return Err("this compositor offers no plutos_agent_provider_v1".to_string());
        }
        adapter.set_verbs(verbs(), Hand(app.clone()));
        // When the adapter needs a turn, the loop takes one.
        let (turn_tx, turns) = mpsc::channel::<()>();
        adapter.set_needs_app(move || {
            let _ = turn_tx.send(());
        });

        let mut win = Win::default();
        surface.commit();
        let serial = loop {
            roundtrip(&mut queue, &mut win)?;
            if let Some(serial) = win.configure.take() {
                break serial;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        xdg.ack_configure(serial);
        let buf = buffer(&shm, &qh)?;
        surface.attach(Some(&buf), 0, 0);
        surface.damage_buffer(0, 0, WIDTH, HEIGHT);
        surface.commit();

        adapter.update_if_active(|| lock(&app).tree());
        surface.commit();
        loop {
            roundtrip(&mut queue, &mut win)?;
            if win.closed {
                return Ok(());
            }
            if let Some(serial) = win.configure.take() {
                xdg.ack_configure(serial);
            }
            let mut turn = false;
            while turns.try_recv().is_ok() {
                turn = true;
            }
            turn |= lock(&app).tick_due();
            // A flood's rounds, each an update of its own.
            for _ in 0..FLOOD_ROUNDS_PER_TURN {
                if !lock(&app).flood_round() {
                    break;
                }
                adapter.update_if_active(|| lock(&app).tree());
                turn = true;
            }
            if turn {
                // The tree first (and what the reader asked, done), then the
                // picture that shows it, whose commit carries the tree's seq.
                adapter.update_if_active(|| lock(&app).tree());
                surface.damage_buffer(0, 0, 1, 1);
                surface.commit();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
