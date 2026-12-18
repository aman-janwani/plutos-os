//! Saved passwords (D1): kept in the system keyring, never on disk anywhere
//! else, and never in a private window.
//!
//! - [`Keyring`] lists the users saved for an origin ([`Login`] holds no
//!   secret). The secret itself is read only by `fill::fill`, which alone can
//!   make the [`FillPass`] that [`Keyring::secret`] asks for.
//! - [`offer_save`] turns a person's form submit, seen from the `plutos-fill`
//!   world, into a [`SaveOffer`] for the view's own origin. The chrome's save
//!   bar is told the site only ([`save_offer_event`]); the password stays in
//!   this process until "Save" or "Not now".
//!
//! Nothing here logs, prints or emits a secret: [`SaveOffer`]'s `Debug` and
//! every error leave it out.

use std::fmt;

use pikko_browser_core::Origin;
use secrecy::{ExposeSecret, SecretString};

use crate::fill::{FillPass, PageMessage};
use crate::private::PRIVATE_APP_ID;

/// `xdg:schema` of a saved sign-in in the keyring.
pub const LOGIN_SCHEMA: &str = "org.pikkoos.Browser.Login";

/// A sign-in saved for one origin: the user name only, never the secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    pub user: String,
}

/// Why the keyring couldn't do something, in plain words. Never carries a
/// secret or the keyring's own message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyringError {
    /// No keyring answers on the session bus.
    Unavailable,
    /// The keyring stayed locked.
    Locked,
    /// It answered, but the sign-in wasn't saved or removed.
    Failed,
}

impl fmt::Display for KeyringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            KeyringError::Unavailable => "The keyring isn't available.",
            KeyringError::Locked => "The keyring is locked.",
            KeyringError::Failed => "The keyring couldn't save that sign-in.",
        })
    }
}

impl std::error::Error for KeyringError {}

/// Where saved sign-ins live.
pub trait Keyring {
    /// The users saved for exactly this origin.
    fn find(&self, origin: &Origin) -> Vec<Login>;
    /// Saves (or replaces) the sign-in of `user` for `origin`.
    fn store(&self, origin: &Origin, user: &str, secret: SecretString) -> Result<(), KeyringError>;
    /// Forgets the sign-in of `user` for `origin`.
    fn remove(&self, origin: &Origin, user: &str) -> Result<(), KeyringError>;
    /// The secret of `user` for `origin`. Only `fill::fill` can call this: no
    /// one else can make a [`FillPass`].
    fn secret(&self, origin: &Origin, user: &str, pass: &FillPass) -> Option<SecretString>;
}

/// A normal window, or a private one (whose toplevel app id is
/// [`PRIVATE_APP_ID`]). Nothing is offered, saved or filled in a private one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    Normal,
    Private,
}

impl WindowKind {
    pub fn from_app_id(app_id: &str) -> WindowKind {
        if app_id == PRIVATE_APP_ID {
            WindowKind::Private
        } else {
            WindowKind::Normal
        }
    }
}

/// "Save sign-in for <site>?": a person submitted a form with a password on
/// the view's own origin.
pub struct SaveOffer {
    origin: Origin,
    user: String,
    secret: SecretString,
}

impl fmt::Debug for SaveOffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SaveOffer")
            .field("origin", &self.origin.to_string())
            .field("user", &"[user]")
            .field("secret", &"[secret]")
            .finish()
    }
}

/// Why an offer wasn't saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    /// Never in a private window.
    Private,
    Keyring(KeyringError),
}

impl SaveOffer {
    /// The exact origin the sign-in would be saved for.
    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// The site the save bar names: the origin, `https://host[:port]`.
    pub fn site(&self) -> String {
        self.origin.to_string()
    }

    /// "Save": into the keyring, then the secret is dropped.
    pub fn save(self, keyring: &dyn Keyring, window: WindowKind) -> Result<(), SaveError> {
        if window == WindowKind::Private {
            return Err(SaveError::Private);
        }
        keyring
            .store(&self.origin, &self.user, self.secret)
            .map_err(SaveError::Keyring)
    }
}

/// The save offer for a message from the `plutos-fill` world, if it is a
/// person's submit (`isTrusted`, right after their own input) in the top frame
/// of `view_url`'s origin, with a password, for a user not saved there yet.
/// `view_url` is the view's own address, never what the page says.
pub fn offer_save(
    keyring: &dyn Keyring,
    window: WindowKind,
    view_url: &str,
    msg: PageMessage,
) -> Option<SaveOffer> {
    if window == WindowKind::Private {
        return None;
    }
    let PageMessage::Submit {
        trusted: true,
        top: true,
        origin: said,
        user,
        password,
    } = msg
    else {
        return None;
    };
    let origin = Origin::from_url(view_url)?;
    // The page's own word about its origin only narrows: it must agree with
    // the view's address, or the message came from somewhere else.
    if Origin::from_url(&said).as_ref() != Some(&origin) {
        return None;
    }
    if password.expose_secret().is_empty() {
        return None;
    }
    if keyring.find(&origin).iter().any(|l| l.user == user) {
        return None;
    }
    Some(SaveOffer {
        origin,
        user,
        secret: password,
    })
}

/// The chrome's `browser_save_offer` event: the site to name, or `null` to
/// hide the bar. Never the user name or the password.
pub fn save_offer_event(offer: Option<&SaveOffer>) -> String {
    let data = match offer {
        Some(o) => serde_json::json!({ "site": o.site() }),
        None => serde_json::Value::Null,
    };
    serde_json::json!({ "event": "browser_save_offer", "data": data }).to_string()
}

/// The system keyring over the Secret Service (`secret-service`): one item
/// per sign-in, attributes `xdg:schema` = [`LOGIN_SCHEMA`], `origin` and
/// `user`, in the default collection. Each call connects afresh, so a keyring
/// that starts late is found.
pub struct SecretServiceKeyring;

mod secret_service_keyring {
    use std::collections::HashMap;

    use secret_service::blocking::{Collection, SecretService};
    use secret_service::{EncryptionType, Error};

    use super::*;

    fn attrs<'a>(origin: &'a str, user: Option<&'a str>) -> HashMap<&'a str, &'a str> {
        let mut a = HashMap::from([("xdg:schema", LOGIN_SCHEMA), ("origin", origin)]);
        if let Some(u) = user {
            a.insert("user", u);
        }
        a
    }

    fn connect<'a>() -> Result<SecretService<'a>, KeyringError> {
        SecretService::connect(EncryptionType::Dh).map_err(|_| KeyringError::Unavailable)
    }

    fn plain(e: Error) -> KeyringError {
        match e {
            Error::Locked => KeyringError::Locked,
            Error::Unavailable | Error::Zbus(_) | Error::ZbusFdo(_) => KeyringError::Unavailable,
            _ => KeyringError::Failed,
        }
    }

    /// The default collection, or the login one where no default is set.
    fn collection<'a>(ss: &'a SecretService<'a>) -> Result<Collection<'a>, KeyringError> {
        ss.get_default_collection()
            .or_else(|_| ss.get_collection_by_alias("login"))
            .map_err(plain)
    }

    impl Keyring for SecretServiceKeyring {
        fn find(&self, origin: &Origin) -> Vec<Login> {
            let Ok(ss) = connect() else {
                return Vec::new();
            };
            let origin = origin.to_string();
            let Ok(found) = ss.search_items(attrs(&origin, None)) else {
                return Vec::new();
            };
            // Attributes are readable while an item is locked: no secret is
            // touched and no unlock is asked for.
            let mut users: Vec<String> = found
                .unlocked
                .iter()
                .chain(found.locked.iter())
                .filter_map(|item| item.get_attributes().ok())
                .filter(|a| a.get("origin") == Some(&origin))
                .filter_map(|mut a| a.remove("user"))
                .collect();
            users.sort();
            users.dedup();
            users.into_iter().map(|user| Login { user }).collect()
        }

        fn store(
            &self,
            origin: &Origin,
            user: &str,
            secret: SecretString,
        ) -> Result<(), KeyringError> {
            let ss = connect()?;
            let c = collection(&ss)?;
            c.ensure_unlocked().map_err(plain)?;
            let origin = origin.to_string();
            c.create_item(
                &format!("{user} on {origin}"),
                attrs(&origin, Some(user)),
                secret.expose_secret().as_bytes(),
                true,
                "text/plain",
            )
            .map(|_| ())
            .map_err(plain)
        }

        fn remove(&self, origin: &Origin, user: &str) -> Result<(), KeyringError> {
            let ss = connect()?;
            let origin = origin.to_string();
            let found = ss.search_items(attrs(&origin, Some(user))).map_err(plain)?;
            for item in found.unlocked.iter().chain(found.locked.iter()) {
                item.delete().map_err(plain)?;
            }
            Ok(())
        }

        fn secret(&self, origin: &Origin, user: &str, _pass: &FillPass) -> Option<SecretString> {
            let ss = connect().ok()?;
            let origin = origin.to_string();
            let found = ss.search_items(attrs(&origin, Some(user))).ok()?;
            let item = found.unlocked.first().or(found.locked.first())?;
            item.ensure_unlocked().ok()?;
            let bytes = item.get_secret().ok()?;
            String::from_utf8(bytes).ok().map(SecretString::from)
        }
    }
}
