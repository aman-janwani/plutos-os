//! Saved passwords (Task 45i, D1): the rules, against a fake keyring. The
//! secret is read only inside `fill()`, only for the exact origin it was saved
//! for, only into the top frame, and never in a private window. A save is
//! offered only after a person submitted a form.

use std::cell::{Cell, RefCell};

use pikko_browser::fill::{
    Choice, FillPass, FillRefused, Frame, PageMessage, fill, key_offer_for, world_script,
};
use pikko_browser::passwords::{
    Keyring, KeyringError, Login, SaveError, WindowKind, offer_save, save_offer_event,
};
use pikko_browser::private::PRIVATE_APP_ID;
use pikko_browser_core::Origin;
use secrecy::{ExposeSecret, SecretString};

const PW: &str = "correct horse battery staple";

/// A keyring in memory that counts how often a secret was read.
#[derive(Default)]
struct FakeKeyring {
    items: RefCell<Vec<(Origin, String, SecretString)>>,
    reads: Cell<usize>,
}

impl FakeKeyring {
    fn with(origin: &str, user: &str, secret: &str) -> FakeKeyring {
        let k = FakeKeyring::default();
        k.store(&o(origin), user, SecretString::from(secret))
            .unwrap();
        k
    }

    fn stored(&self, origin: &str, user: &str) -> Option<String> {
        self.items
            .borrow()
            .iter()
            .find(|(o2, u, _)| *o2 == o(origin) && u == user)
            .map(|(_, _, s)| s.expose_secret().to_string())
    }
}

impl Keyring for FakeKeyring {
    fn find(&self, origin: &Origin) -> Vec<Login> {
        self.items
            .borrow()
            .iter()
            .filter(|(o2, _, _)| o2 == origin)
            .map(|(_, user, _)| Login { user: user.clone() })
            .collect()
    }

    fn store(&self, origin: &Origin, user: &str, secret: SecretString) -> Result<(), KeyringError> {
        let mut items = self.items.borrow_mut();
        items.retain(|(o2, u, _)| !(o2 == origin && u == user));
        items.push((origin.clone(), user.to_string(), secret));
        Ok(())
    }

    fn remove(&self, origin: &Origin, user: &str) -> Result<(), KeyringError> {
        self.items
            .borrow_mut()
            .retain(|(o2, u, _)| !(o2 == origin && u == user));
        Ok(())
    }

    fn secret(&self, origin: &Origin, user: &str, _pass: &FillPass) -> Option<SecretString> {
        self.reads.set(self.reads.get() + 1);
        self.items
            .borrow()
            .iter()
            .find(|(o2, u, _)| o2 == origin && u == user)
            .map(|(_, _, s)| s.clone())
    }
}

fn o(url: &str) -> Origin {
    Origin::from_url(url).expect("an http(s) address")
}

fn choice(origin: &str, user: &str) -> Choice {
    Choice {
        origin: o(origin),
        user: user.into(),
    }
}

fn submit(trusted: bool, top: bool, origin: &str, user: &str, password: &str) -> PageMessage {
    let json = serde_json::json!({
        "kind": "submit",
        "trusted": trusted,
        "top": top,
        "origin": origin,
        "user": user,
        "password": password,
    });
    PageMessage::parse(&json.to_string()).expect("a submit message")
}

#[test]
fn login_lists_users_never_secrets() {
    let k = FakeKeyring::with("https://example.com", "ada", PW);
    k.store(
        &o("https://example.com"),
        "grace",
        SecretString::from("other secret"),
    )
    .unwrap();

    // A Login is the user name and nothing else (this literal stops compiling
    // if a field is added).
    let logins = k.find(&o("https://example.com"));
    let users: Vec<&str> = logins.iter().map(|l| l.user.as_str()).collect();
    assert_eq!(users, ["ada", "grace"]);
    assert_eq!(logins[0], Login { user: "ada".into() });
    let shown = format!("{logins:?}");
    assert!(
        !shown.contains(PW) && !shown.contains("other secret"),
        "{shown}"
    );
    assert_eq!(k.reads.get(), 0, "listing logins reads no secret");

    // Nothing that carries a password prints it.
    let msg = submit(true, true, "https://example.com", "ada", PW);
    assert!(!format!("{msg:?}").contains(PW));
    let offer = offer_save(
        &FakeKeyring::default(),
        WindowKind::Normal,
        "https://example.com/login",
        msg,
    )
    .expect("an offer");
    assert!(!format!("{offer:?}").contains(PW));
    let event = save_offer_event(Some(&offer));
    assert!(!event.contains(PW), "{event}");
    assert!(
        !event.contains("ada"),
        "the chrome is told the site only: {event}"
    );
    assert!(event.contains("https://example.com"), "{event}");

    let filled = fill(
        &k,
        WindowKind::Normal,
        &choice("https://example.com", "ada"),
        "https://example.com/login",
    )
    .expect("a fill");
    assert!(!format!("{filled:?}").contains(PW));
    assert_eq!(filled.secret().expose_secret(), PW);
    assert_eq!(filled.user(), "ada");
    assert_eq!(filled.origin(), &o("https://example.com"));
}

#[test]
fn fill_only_for_the_exact_origin() {
    let k = FakeKeyring::with("https://example.com", "ada", PW);
    let ada = choice("https://example.com", "ada");

    for page in [
        "https://example.com/",
        "https://example.com/login?next=/inbox#top",
        "https://EXAMPLE.com:443/login",
    ] {
        let got = fill(&k, WindowKind::Normal, &ada, page);
        assert_eq!(
            got.map(|f| f.secret().expose_secret().to_string()),
            Ok(PW.into()),
            "{page}"
        );
    }
    let reads = k.reads.get();

    for page in [
        "https://mail.example.com/login",
        "http://example.com/login",
        "https://example.com:8443/login",
        "https://example.com.attacker.test/login",
        "https://attacker.test/?q=https://example.com/",
        "about:blank",
        "file:///home/ada/login.html",
        "data:text/html,<input type=password>",
        "",
    ] {
        assert_eq!(
            fill(&k, WindowKind::Normal, &ada, page).err(),
            Some(FillRefused::OtherSite),
            "{page}"
        );
    }
    // A login saved for another origin is not offered here at all.
    assert_eq!(
        fill(
            &k,
            WindowKind::Normal,
            &choice("https://mail.example.com", "ada"),
            "https://mail.example.com/",
        )
        .err(),
        Some(FillRefused::NoSuchLogin)
    );
    assert_eq!(
        fill(
            &k,
            WindowKind::Normal,
            &choice("https://example.com", "mallory"),
            "https://example.com/",
        )
        .err(),
        Some(FillRefused::NoSuchLogin)
    );
    assert_eq!(k.reads.get(), reads, "a refused fill reads no secret");

    // An IDN host is kept in its xn-- form, as the page's location.origin is,
    // and the same site is the same site whichever way it was written.
    assert_eq!(
        o("https://bücher.example/").to_string(),
        "https://xn--bcher-kva.example"
    );
    let idn = FakeKeyring::with("https://bücher.example", "ada", PW);
    let ada = choice("https://xn--bcher-kva.example", "ada");
    for page in [
        "https://bücher.example/login",
        "https://xn--bcher-kva.example/login",
    ] {
        assert!(fill(&idn, WindowKind::Normal, &ada, page).is_ok(), "{page}");
    }
    assert_eq!(
        fill(&idn, WindowKind::Normal, &ada, "https://bucher.example/").err(),
        Some(FillRefused::OtherSite)
    );
}

#[test]
fn fill_never_into_a_frame_of_another_origin() {
    let k = FakeKeyring::with("https://example.com", "ada", PW);
    let page = "https://example.com/login";
    let focus = |top: bool, origin: &str, by_person: bool| {
        PageMessage::parse(
            &serde_json::json!({
                "kind": "focus", "top": top, "origin": origin, "by_person": by_person,
                "rect": {"x": 1, "y": 2, "w": 3, "h": 4},
            })
            .to_string(),
        )
        .unwrap()
    };

    // Only the person's own focus in the top frame, on the view's own origin,
    // offers the key icon. A frame's focus is taken as a frame's.
    assert_eq!(
        key_offer_for(&focus(true, "https://example.com", true), page),
        Some(o("https://example.com"))
    );
    for (msg, why) in [
        (
            focus(false, "https://attacker.test", true),
            "a frame of another origin",
        ),
        (
            focus(false, "https://example.com", true),
            "a frame of the same origin",
        ),
        (
            focus(true, "https://attacker.test", true),
            "a top frame that names another origin",
        ),
        (
            focus(true, "https://example.com", false),
            "the page's own focus",
        ),
    ] {
        assert_eq!(key_offer_for(&msg, page), None, "{why}");
    }
    assert_eq!(
        focus(false, "https://attacker.test", true).frame(),
        Frame::Sub(Some(o("https://attacker.test")))
    );
    // A frame's submit offers nothing.
    assert!(
        offer_save(
            &FakeKeyring::default(),
            WindowKind::Normal,
            page,
            submit(true, false, "https://attacker.test", "ada", PW)
        )
        .is_none()
    );
    // A page that says it is the top frame, on another site, is judged by the
    // view's own address.
    assert_eq!(
        fill(
            &k,
            WindowKind::Normal,
            &choice("https://example.com", "ada"),
            "https://attacker.test/"
        )
        .err(),
        Some(FillRefused::OtherSite)
    );
    assert_eq!(k.reads.get(), 0, "no secret was read");
}

#[test]
fn save_offered_only_after_a_trusted_submit() {
    let k = FakeKeyring::default();
    let page = "https://example.com/login";

    // A person's submit: offered for the view's own origin, then saved.
    let offer = offer_save(
        &k,
        WindowKind::Normal,
        page,
        submit(true, true, "https://example.com", "ada", PW),
    )
    .expect("offered after a person's submit");
    assert_eq!(offer.site(), "https://example.com");
    offer.save(&k, WindowKind::Normal).unwrap();
    assert_eq!(k.stored("https://example.com", "ada").as_deref(), Some(PW));

    let none = |msg: PageMessage, why: &str| {
        assert!(
            offer_save(&FakeKeyring::default(), WindowKind::Normal, page, msg).is_none(),
            "{why}"
        );
    };
    none(
        submit(false, true, "https://example.com", "ada", PW),
        "a script's submit",
    );
    none(
        submit(true, false, "https://example.com", "ada", PW),
        "a frame's submit",
    );
    none(
        submit(true, true, "https://attacker.test", "ada", PW),
        "a submit that names another origin",
    );
    none(
        submit(true, true, "https://example.com", "ada", ""),
        "an empty password",
    );
    none(
        PageMessage::parse(
            r#"{"kind":"focus","top":true,"origin":"https://example.com","rect":{"x":0,"y":0,"w":10,"h":10},"by_person":true}"#,
        )
        .unwrap(),
        "a focus is not a submit",
    );
    // Not on a page with no web origin.
    assert!(
        offer_save(
            &FakeKeyring::default(),
            WindowKind::Normal,
            "about:blank",
            submit(true, true, "null", "ada", PW)
        )
        .is_none()
    );
    // Not again for a user already saved for that origin.
    assert!(
        offer_save(
            &k,
            WindowKind::Normal,
            page,
            submit(true, true, "https://example.com", "ada", PW)
        )
        .is_none()
    );

    // What the page says is read strictly: no unknown kinds, no missing fields.
    for bad in [
        "",
        "not json",
        r#"{"kind":"fill","user":"ada","password":"x"}"#,
        r#"{"kind":"submit","trusted":true,"top":true,"origin":"https://example.com","user":"ada"}"#,
        r#"{"kind":"submit","trusted":"yes","top":true,"origin":"https://example.com","user":"ada","password":"x"}"#,
    ] {
        assert!(PageMessage::parse(bad).is_none(), "{bad}");
    }
    // An origin string longer than any real one is refused, whatever the kind.
    let long = format!("https://{}.example", "a".repeat(3000));
    for kind in ["focus", "submit"] {
        let json = serde_json::json!({
            "kind": kind, "top": true, "origin": long, "by_person": true,
            "rect": {"x": 0, "y": 0, "w": 1, "h": 1},
            "trusted": true, "user": "ada", "password": "x",
        });
        assert!(PageMessage::parse(&json.to_string()).is_none(), "{kind}");
    }
}

#[test]
fn private_never_offers_or_saves() {
    assert_eq!(WindowKind::from_app_id(PRIVATE_APP_ID), WindowKind::Private);
    assert_eq!(
        WindowKind::from_app_id("org.pikkoos.Browser"),
        WindowKind::Normal
    );

    let k = FakeKeyring::with("https://example.com", "ada", PW);
    let page = "https://example.com/login";

    // No offer, whatever the page sends.
    assert!(
        offer_save(
            &k,
            WindowKind::Private,
            page,
            submit(true, true, "https://example.com", "grace", PW)
        )
        .is_none()
    );

    // An offer carried into a private window is not saved.
    let offer = offer_save(
        &k,
        WindowKind::Normal,
        page,
        submit(true, true, "https://example.com", "grace", PW),
    )
    .unwrap();
    assert_eq!(offer.save(&k, WindowKind::Private), Err(SaveError::Private));
    assert_eq!(k.stored("https://example.com", "grace"), None);

    // No fill and no secret read.
    assert_eq!(
        fill(
            &k,
            WindowKind::Private,
            &choice("https://example.com", "ada"),
            page,
        )
        .err(),
        Some(FillRefused::Private)
    );
    assert_eq!(k.reads.get(), 0);

    // The fill world's script is never put into a private window's pages.
    assert!(world_script(WindowKind::Private).is_none());
    let script = world_script(WindowKind::Normal).expect("the fill world's script");
    assert!(script.contains("isTrusted"));
}
