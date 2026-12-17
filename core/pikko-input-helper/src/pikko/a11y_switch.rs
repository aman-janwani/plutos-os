//! The accessibility switch (R16). Firefox and Chromium only build their
//! page trees once `org.a11y.Status.IsEnabled` is true, so during a look or a
//! session the helper sets it and puts the old value back afterwards.
//!
//! `A11yStatus` is the seam to the bus: `ZbusA11yStatus` (Linux) talks to the
//! session bus, tests use a fake. `A11ySwitch` restores in `Drop`, so a panic
//! or an early return still puts the setting back.

/// The `org.a11y.Status.IsEnabled` property.
pub trait A11yStatus {
    /// The current value, or None if it can't be read.
    fn get(&self) -> Option<bool>;
    /// Sets it; false if that failed.
    fn set(&self, on: bool) -> bool;
}

/// Holds the switch on. Dropping it restores what was there before.
pub struct A11ySwitch<'a> {
    bus: &'a dyn A11yStatus,
    /// The value to put back; None when nothing was changed.
    restore: Option<bool>,
}

impl<'a> A11ySwitch<'a> {
    /// Turns the switch on. If it is already on, nothing is changed and
    /// nothing is restored (someone else, such as Orca, owns it). A value that
    /// can't be read counts as off, the desktop's default.
    pub fn on(bus: &'a dyn A11yStatus) -> A11ySwitch<'a> {
        let old = bus.get().unwrap_or(false);
        let restore = if old {
            None
        } else if bus.set(true) {
            Some(false)
        } else {
            None
        };
        A11ySwitch { bus, restore }
    }
}

impl A11ySwitch<'_> {
    /// This switch turned the setting on (it was off before).
    pub fn changed(&self) -> bool {
        self.restore.is_some()
    }
}

impl Drop for A11ySwitch<'_> {
    fn drop(&mut self) {
        if let Some(old) = self.restore.take() {
            self.bus.set(old);
        }
    }
}

#[cfg(target_os = "linux")]
pub use zbus_status::ZbusA11yStatus;

#[cfg(target_os = "linux")]
mod zbus_status {
    use std::time::Duration;

    use zbus::{Connection, OwnedVariant, Variant};

    use super::A11yStatus;

    const CALL_TIMEOUT: Duration = Duration::from_secs(2);
    const IFACE_STATUS: &str = "org.a11y.Status";
    const IFACE_PROPERTIES: &str = "org.freedesktop.DBus.Properties";

    /// The real property, on the session bus. Owns a small runtime and blocks
    /// on it: call from a plain thread, never from inside an async task.
    pub struct ZbusA11yStatus {
        rt: tokio::runtime::Runtime,
        conn: Connection,
    }

    impl ZbusA11yStatus {
        pub fn connect() -> Result<Self, String> {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| format!("runtime: {e}"))?;
            let conn = rt
                .block_on(Connection::session())
                .map_err(|e| format!("session bus: {e}"))?;
            Ok(Self { rt, conn })
        }
    }

    impl A11yStatus for ZbusA11yStatus {
        fn get(&self) -> Option<bool> {
            self.rt.block_on(async {
                let call = self.conn.call_method(
                    Some("org.a11y.Bus"),
                    "/org/a11y/bus",
                    Some(IFACE_PROPERTIES),
                    "Get",
                    &(IFACE_STATUS, "IsEnabled"),
                );
                let m = tokio::time::timeout(CALL_TIMEOUT, call).await.ok()?.ok()?;
                let v: OwnedVariant = m.body().deserialize().ok()?;
                bool::try_from(v).ok()
            })
        }

        fn set(&self, on: bool) -> bool {
            self.rt.block_on(async {
                let args = (IFACE_STATUS, "IsEnabled", Variant::from(on));
                let call = self.conn.call_method(
                    Some("org.a11y.Bus"),
                    "/org/a11y/bus",
                    Some(IFACE_PROPERTIES),
                    "Set",
                    &args,
                );
                matches!(tokio::time::timeout(CALL_TIMEOUT, call).await, Ok(Ok(_)))
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use super::*;

    struct Fake {
        value: Cell<Option<bool>>,
        sets: RefCell<Vec<bool>>,
    }

    impl Fake {
        fn new(v: Option<bool>) -> Self {
            Fake {
                value: Cell::new(v),
                sets: RefCell::new(Vec::new()),
            }
        }
    }

    impl A11yStatus for Fake {
        fn get(&self) -> Option<bool> {
            self.value.get()
        }
        fn set(&self, on: bool) -> bool {
            self.sets.borrow_mut().push(on);
            self.value.set(Some(on));
            true
        }
    }

    #[test]
    fn a11y_switch_restores_the_old_value_even_on_panic() {
        let fake = Fake::new(Some(false));
        let r = catch_unwind(AssertUnwindSafe(|| {
            let _on = A11ySwitch::on(&fake);
            assert_eq!(fake.get(), Some(true));
            panic!("a look went wrong");
        }));
        assert!(r.is_err());
        assert_eq!(fake.get(), Some(false));
        assert_eq!(*fake.sets.borrow(), vec![true, false]);
    }

    #[test]
    fn a11y_switch_leaves_true_alone_when_already_true() {
        let fake = Fake::new(Some(true));
        drop(A11ySwitch::on(&fake));
        assert_eq!(fake.get(), Some(true));
        assert!(fake.sets.borrow().is_empty(), "nothing was written");
    }

    #[test]
    fn a11y_switch_treats_an_unreadable_value_as_off() {
        let fake = Fake::new(None);
        drop(A11ySwitch::on(&fake));
        assert_eq!(*fake.sets.borrow(), vec![true, false]);
    }
}
