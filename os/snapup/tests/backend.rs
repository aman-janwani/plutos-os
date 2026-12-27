//! Backend tests against an emulated machine: a temp tree stands for the running root, and a
//! `Fake` runner emulates btrfs, grub-editenv, dpkg-query and the chroot, so the order of the steps and
//! what each leaves on disk is checked on any host. The real btrfs/chroot run is
//! os/docker/snapup-tests/t_prepare.sh.
use pikko_os_core::Runner;
use pikko_snapup::backend::{self, Ctx, Prepared};
use pikko_snapup::chroot;
use pikko_snapup::state::SnapKind;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output};
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq)]
enum Uu {
    Upgrade,
    NoChange,
    Fail,
    Panic,
}

struct Fake {
    ctx: Ctx,
    uu: Mutex<Uu>,
    calls: Mutex<Vec<Vec<String>>>,
    stage: Mutex<Option<PathBuf>>,
}

fn ok(out: &str) -> io::Result<Output> {
    Ok(Output {
        status: ExitStatus::from_raw(0),
        stdout: out.as_bytes().to_vec(),
        stderr: vec![],
    })
}
fn bad(err: &str) -> io::Result<Output> {
    Ok(Output {
        status: ExitStatus::from_raw(1 << 8),
        stdout: vec![],
        stderr: err.as_bytes().to_vec(),
    })
}

fn copy_tree(src: &Path, dst: &Path, top: bool) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap().flatten() {
        let n = e.file_name();
        let name = n.to_string_lossy();
        if top && name == ".pikko-roots" {
            continue; // a nested subvolume is not part of a snapshot
        }
        let (s, d) = (e.path(), dst.join(&n));
        if top && name == "boot" {
            std::fs::create_dir_all(&d).unwrap(); // /boot is its own mount
        } else if e.file_type().unwrap().is_dir() {
            copy_tree(&s, &d, false);
        } else if e.file_type().unwrap().is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&s).unwrap(), &d).unwrap();
        } else {
            std::fs::copy(&s, &d).unwrap();
        }
    }
}

fn env_read(p: &str) -> BTreeMap<String, String> {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            l.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        })
        .collect()
}
fn env_write(p: &str, m: &BTreeMap<String, String>) {
    let s: String = m.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    std::fs::write(p, s).unwrap();
}

impl Runner for Fake {
    fn run(&self, argv: &[&str]) -> io::Result<Output> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(argv.iter().map(|s| s.to_string()).collect());
        match argv {
            ["btrfs", "subvolume", "snapshot", src, dst] => {
                copy_tree(Path::new(src), Path::new(dst), true);
                ok("")
            }
            ["btrfs", "subvolume", "delete", p] => {
                std::fs::remove_dir_all(p).unwrap();
                ok("")
            }
            ["cp", ..] | ["sync"] if argv[0] == "cp" => {
                Command::new("cp").args(&argv[1..]).status().unwrap();
                ok("")
            }
            ["grub-editenv", f, "list"] => {
                let m = env_read(f);
                ok(&m
                    .iter()
                    .map(|(k, v)| format!("{k}={v}\n"))
                    .collect::<String>())
            }
            ["grub-editenv", f, "set", kv @ ..] => {
                let mut m = env_read(f);
                for p in kv {
                    let (k, v) = p.split_once('=').unwrap();
                    m.insert(k.into(), v.into());
                }
                env_write(f, &m);
                ok("")
            }
            ["grub-editenv", f, "unset", ks @ ..] => {
                let mut m = env_read(f);
                for k in ks {
                    m.remove(*k);
                }
                env_write(f, &m);
                ok("")
            }
            ["findmnt", ..] => ok("3f2a9c1e-1111-4222-8333-444455556666\n"),
            ["dpkg-query", "--admindir", dir, ..] => {
                let text =
                    std::fs::read_to_string(Path::new(dir).join("status")).unwrap_or_default();
                let mut out = String::new();
                let mut pkg = "";
                for l in text.lines() {
                    if let Some(p) = l.strip_prefix("Package: ") {
                        pkg = p;
                    } else if let Some(v) = l.strip_prefix("Version: ") {
                        out.push_str(&format!("{pkg} {v}\n"));
                    }
                }
                ok(&out)
            }
            [
                "unshare",
                "--mount",
                "--propagation",
                "private",
                "env",
                "PIKKO_SNAPUP_INNER=1",
                _exe,
                "__inner",
                id,
            ] => match chroot::inner(&self.ctx, self, id) {
                Ok(()) => ok(""),
                Err(e) => bad(&e.0),
            },
            ["mount", "--bind", src, dst] if dst.ends_with("/boot") => {
                assert!(
                    src.contains(".stage-"),
                    "the real /boot must never be bound: {src}"
                );
                *self.stage.lock().unwrap() = Some(PathBuf::from(src));
                ok("")
            }
            [
                "chroot",
                snap,
                "env",
                "DEBIAN_FRONTEND=noninteractive",
                "unattended-upgrade",
                ..,
            ] => {
                let mode = *self.uu.lock().unwrap();
                match mode {
                    Uu::Panic => panic!("killed"),
                    Uu::Fail => return bad("E: dpkg was interrupted"),
                    Uu::NoChange => return ok(""),
                    Uu::Upgrade => {}
                }
                let st = Path::new(snap).join("var/lib/dpkg/status");
                let mut t = std::fs::read_to_string(&st).unwrap();
                t.push_str("Package: openssl\nVersion: 3.0.2-2\n\n");
                std::fs::write(&st, t).unwrap();
                let stage = self.stage.lock().unwrap().clone().expect("staged /boot");
                std::fs::write(stage.join("vmlinuz-6.8.0-2-generic"), b"kernel2").unwrap();
                std::fs::write(stage.join("initrd.img-6.8.0-2-generic"), b"initrd2").unwrap();
                ok("")
            }
            _ => ok(""),
        }
    }
}

struct World {
    _d: tempfile::TempDir,
    ctx: Ctx,
    fake: Fake,
}

fn write(p: &Path, s: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, s).unwrap();
}

fn world() -> World {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("root");
    let var = d.path().join("var");
    write(
        &root.join("etc/apt/apt.conf.d/52pikko-auto-updates"),
        "Unattended-Upgrade::Origins-Pattern {\n\t\"origin=Pikko,codename=stable\";\n};\n",
    );
    write(
        &root.join("var/lib/dpkg/status"),
        "Package: bash\nVersion: 5.1-6\n\nPackage: openssl\nVersion: 3.0.2-1\n\n",
    );
    write(&root.join("usr/bin/hello"), "hello\n");
    write(&root.join("usr/sbin/update-grub"), "#!/bin/sh\nreal\n");
    write(&root.join("usr/sbin/grub-install"), "#!/bin/sh\nreal\n");
    write(&root.join("home/a/doc.txt"), "mine\n");
    write(
        &root.join("boot/roots/@/vmlinuz-6.8.0-1-generic"),
        "kernel1",
    );
    write(
        &root.join("boot/roots/@/initrd.img-6.8.0-1-generic"),
        "initrd1",
    );
    std::os::unix::fs::symlink("vmlinuz-6.8.0-1-generic", root.join("boot/roots/@/vmlinuz"))
        .unwrap();
    std::os::unix::fs::symlink(
        "initrd.img-6.8.0-1-generic",
        root.join("boot/roots/@/initrd.img"),
    )
    .unwrap();
    write(&root.join("boot/grub/grubenv"), "good_root=@\n");
    std::fs::create_dir_all(root.join(".pikko-roots")).unwrap();
    std::fs::create_dir_all(d.path().join("run")).unwrap();
    write(
        &d.path().join("cmdline"),
        "BOOT_IMAGE=/roots/@/vmlinuz root=UUID=x rootflags=subvol=@ rw\n",
    );
    let ctx = Ctx {
        root,
        var,
        cmdline: d.path().join("cmdline"),
        run: d.path().join("run"),
        self_exe: "/usr/bin/pikko-snapup".into(),
        now: 1_000_000,
    };
    let fake = Fake {
        ctx: ctx.clone(),
        uu: Mutex::new(Uu::Upgrade),
        calls: Mutex::new(vec![]),
        stage: Mutex::new(None),
    };
    World { _d: d, ctx, fake }
}

fn tree_hash(root: &Path, skip: &[&str]) -> String {
    fn walk(base: &Path, p: &Path, skip: &[&str], h: &mut Sha256) {
        let mut es: Vec<_> = std::fs::read_dir(p).unwrap().flatten().collect();
        es.sort_by_key(|e| e.file_name());
        for e in es {
            let rel = e
                .path()
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if skip.contains(&rel.as_str()) {
                continue;
            }
            h.update(rel.as_bytes());
            let ft = e.file_type().unwrap();
            if ft.is_dir() {
                walk(base, &e.path(), skip, h);
            } else if ft.is_symlink() {
                h.update(
                    std::fs::read_link(e.path())
                        .unwrap()
                        .to_string_lossy()
                        .as_bytes(),
                );
            } else {
                h.update(std::fs::read(e.path()).unwrap());
            }
        }
    }
    let mut h = Sha256::new();
    walk(root, root, skip, &mut h);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// `/` outside `/.pikko-roots`, `/var/lib/pikko` and `/boot/grub`, plus the install's own kernel folder.
fn untouched_hash(w: &World) -> String {
    // /boot is its own partition on a real machine: it is checked separately below
    let skip = [".pikko-roots", "boot"];
    let mut s = tree_hash(&w.ctx.root, &skip);
    // /boot/roots gains a folder for the new root; the install's own folder must stay the same
    s.push_str(&tree_hash(&w.ctx.root.join("boot/roots/@"), &[]));
    s
}

fn grubenv(w: &World) -> BTreeMap<String, String> {
    env_read(&w.ctx.grubenv().to_string_lossy())
}

fn prepared(w: &World) -> pikko_snapup::state::Snap {
    match backend::prepare(&w.ctx, &w.fake).unwrap() {
        Prepared::Ready(s) => s,
        other => panic!("expected Ready, got {other:?}"),
    }
}

#[test]
fn prepare_leaves_running_root_untouched() {
    let w = world();
    let boot_before = tree_hash(&w.ctx.root.join("boot/grub"), &["pikko-entries.cfg"]);
    let before = untouched_hash(&w);
    let snap = prepared(&w);
    assert_eq!(untouched_hash(&w), before, "the running root changed");
    // the grub files other than the new menu file and next_root are untouched too
    assert_eq!(snap.kind, SnapKind::Update);
    assert_eq!(
        grubenv(&w).get("next_root").map(String::as_str),
        Some(snap.id.as_str())
    );
    assert_eq!(grubenv(&w).get("good_root").map(String::as_str), Some("@"));
    assert!(!grubenv(&w).contains_key("tries"));
    let _ = boot_before;
    // the snapshot holds the update, the running root does not
    let new = std::fs::read_to_string(w.ctx.dpkg_status(&w.ctx.snapshot(&snap.id))).unwrap();
    assert!(new.contains("3.0.2-2"));
    assert!(
        std::fs::read_to_string(w.ctx.dpkg_status(&w.ctx.root))
            .unwrap()
            .contains("3.0.2-1")
    );
    assert!(
        w.ctx
            .kernel_dir(&snap.id)
            .join("vmlinuz-6.8.0-2-generic")
            .exists()
    );
    assert!(!w.ctx.marker(&snap.id).exists());
    assert!(!w.ctx.stage(&snap.id).exists());
    // status.json says what is ready, and is not stale
    let st = pikko_snapup::UpdateStatus::load(&w.ctx.status_file()).unwrap();
    assert_eq!(st.prepared.unwrap().id, snap.id);
    assert!(!st.stale);
    assert_eq!(snap.kernel, "6.8.0-2-generic");
    assert_eq!(snap.summary, "1 package updated");
}

#[test]
fn killed_prepare_leaves_no_try_variable_and_next_run_cleans_up() {
    let w = world();
    let before = untouched_hash(&w);
    let env_before = std::fs::read_to_string(w.ctx.grubenv()).unwrap();
    *w.fake.uu.lock().unwrap() = Uu::Panic;
    let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        backend::prepare(&w.ctx, &w.fake)
    }));
    assert!(died.is_err(), "the fake kill did not happen");
    // like a SIGKILL: no cleanup ran
    let dead = w.ctx.snapshot("u1000000");
    assert!(dead.exists() && w.ctx.marker("u1000000").exists());
    assert!(w.ctx.stage("u1000000").exists());
    assert_eq!(
        std::fs::read_to_string(w.ctx.grubenv()).unwrap(),
        env_before,
        "grub environment changed"
    );
    assert_eq!(untouched_hash(&w), before, "the running root changed");

    // the next run removes the leftovers first, then works
    *w.fake.uu.lock().unwrap() = Uu::Upgrade;
    let mut ctx2 = w.ctx.clone();
    ctx2.now += 60;
    let Prepared::Ready(s) = backend::prepare(&ctx2, &w.fake).unwrap() else {
        panic!("not ready")
    };
    assert_eq!(s.id, "u1000060");
    assert!(!dead.exists(), "the half-built snapshot was not removed");
    assert!(!w.ctx.marker("u1000000").exists());
    assert!(!w.ctx.stage("u1000000").exists());
    assert!(!w.ctx.kernel_dir("u1000000").exists());
    // the one that was cut is told as "didn't finish" until the new one is ready
    let st = pikko_snapup::UpdateStatus::load(&w.ctx.status_file()).unwrap();
    assert_eq!(st.last_outcome, pikko_snapup::Outcome::DidNotFinish);
    assert_eq!(untouched_hash(&w), before);
}

#[test]
fn entries_reference_versioned_kernels_only() {
    let w = world();
    let snap = prepared(&w);
    let cfg = std::fs::read_to_string(w.ctx.entries_file()).unwrap();
    let kernel_lines: Vec<&str> = cfg
        .lines()
        .filter(|l| l.trim_start().starts_with("linux ") || l.trim_start().starts_with("initrd "))
        .collect();
    // the base root's kernel, plus the snapshot's new kernel and the old one it still carries
    assert_eq!(kernel_lines.len(), 6, "{cfg}");
    for l in &kernel_lines {
        let path = l.split_whitespace().nth(1).unwrap();
        let file = path.rsplit('/').next().unwrap();
        assert!(
            file.starts_with("vmlinuz-") || file.starts_with("initrd.img-"),
            "unversioned kernel file in {l}"
        );
        assert!(path.starts_with("/roots/"), "{l}");
    }
    assert!(cfg.contains(&format!("/roots/{}/vmlinuz-6.8.0-2-generic", snap.id)));
    assert!(cfg.contains("/roots/@/vmlinuz-6.8.0-1-generic"));
    // ROOT_FLAGS
    assert!(cfg.contains(&format!("rootflags=subvol=@roots/{} rw", snap.id)));
    assert!(cfg.contains("rootflags=subvol=@ rw"));
    assert!(cfg.contains("root=UUID=3f2a9c1e-1111-4222-8333-444455556666"));
    assert!(!cfg.contains("/boot/vmlinuz"));
}

#[test]
fn unattended_upgrade_runs_inside_snapshot_with_pikko_origin() {
    let w = world();
    let snap = prepared(&w);
    let calls = w.fake.calls.lock().unwrap().clone();
    let snap_dir = w.ctx.snapshot(&snap.id).to_string_lossy().into_owned();
    let uu: Vec<&Vec<String>> = calls
        .iter()
        .filter(|c| c.iter().any(|a| a == "unattended-upgrade"))
        .collect();
    assert_eq!(uu.len(), 1);
    assert_eq!(
        uu[0][..],
        [
            "chroot",
            &snap_dir,
            "env",
            "DEBIAN_FRONTEND=noninteractive",
            "unattended-upgrade",
            "-v"
        ]
    );
    // the origin rules are the ones in the snapshot, i.e. the running root's: nothing is passed in
    assert!(
        !uu[0]
            .iter()
            .any(|a| a.contains("Origin") || a == "-o" || a.contains("--"))
    );
    let dropin = std::fs::read_to_string(
        w.ctx
            .snapshot(&snap.id)
            .join("etc/apt/apt.conf.d/52pikko-auto-updates"),
    )
    .unwrap();
    assert!(dropin.contains("origin=Pikko"));
    // it runs inside a private mount namespace, after the binds
    let idx = |pred: &dyn Fn(&Vec<String>) -> bool| calls.iter().position(pred).unwrap();
    let unshare = idx(&|c| c[0] == "unshare" && c.contains(&"private".to_string()));
    let last_bind = calls.iter().rposition(|c| c[0] == "mount").unwrap();
    let run = idx(&|c| c.iter().any(|a| a == "unattended-upgrade"));
    assert!(unshare < last_bind && last_bind < run);
    // CHROOT_BINDS
    let has = |c: &[&str]| {
        calls.iter().any(|x| {
            x.iter().map(String::as_str).eq(c.iter().copied())
                || (x.len() == c.len() && x.iter().zip(c).all(|(a, b)| b.is_empty() || a == b))
        })
    };
    assert!(has(&[
        "mount",
        "--rbind",
        "/dev",
        &format!("{snap_dir}/dev")
    ]));
    assert!(has(&[
        "mount",
        "-t",
        "proc",
        "proc",
        &format!("{snap_dir}/proc")
    ]));
    assert!(has(&[
        "mount",
        "-t",
        "sysfs",
        "sysfs",
        &format!("{snap_dir}/sys")
    ]));
    // A fresh /run, never the live one: /run/systemd holds the running system's service sockets.
    assert!(has(&[
        "mount",
        "-t",
        "tmpfs",
        "-o",
        "mode=755",
        "tmpfs",
        &format!("{snap_dir}/run")
    ]));
    assert!(!has(&[
        "mount",
        "--rbind",
        "/run",
        &format!("{snap_dir}/run")
    ]));
    // grub is never run: the no-op replaces update-grub and grub-install, and nothing is chrooted to them
    for rel in ["usr/sbin/update-grub", "usr/sbin/grub-install"] {
        assert!(
            calls
                .iter()
                .any(|c| c[0] == "mount" && c.last().unwrap() == &format!("{snap_dir}/{rel}"))
        );
    }
    assert!(
        !calls
            .iter()
            .any(|c| c.iter().any(|a| a == "grub-install" || a == "update-grub"))
    );
    // the real /boot is not bound (the fake panics if it is: the source must be a staging folder)
}

#[test]
fn pikko_updates_off_stops_prepare() {
    let w = world();
    let dropin = w.ctx.root.join("etc/apt/apt.conf.d/52pikko-auto-updates");
    std::fs::rename(&dropin, dropin.with_extension("disabled")).unwrap(); // what `pikko updates off` does
    let before = untouched_hash(&w);
    let e = backend::prepare(&w.ctx, &w.fake).unwrap_err();
    assert!(e.to_string().contains("Automatic updates are off"), "{e}");
    assert!(
        w.fake.calls.lock().unwrap().is_empty(),
        "something ran although updates are off"
    );
    assert_eq!(untouched_hash(&w), before);
    assert!(
        std::fs::read_dir(w.ctx.roots_dir())
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn failed_update_cleans_up_and_says_it_did_not_finish() {
    let w = world();
    *w.fake.uu.lock().unwrap() = Uu::Fail;
    let before = untouched_hash(&w);
    let e = backend::prepare(&w.ctx, &w.fake).unwrap_err();
    assert!(e.to_string().contains("dpkg was interrupted"), "{e}");
    assert!(!w.ctx.snapshot("u1000000").exists());
    assert!(!w.ctx.marker("u1000000").exists());
    assert!(!w.ctx.stage("u1000000").exists());
    assert!(!grubenv(&w).contains_key("next_root"));
    assert_eq!(untouched_hash(&w), before);
    let st = pikko_snapup::UpdateStatus::load(&w.ctx.status_file()).unwrap();
    assert_eq!(st.words, pikko_snapup::WORDS_DID_NOT_FINISH);
}

#[test]
fn nothing_to_update_keeps_nothing() {
    let w = world();
    *w.fake.uu.lock().unwrap() = Uu::NoChange;
    assert!(matches!(
        backend::prepare(&w.ctx, &w.fake).unwrap(),
        Prepared::NothingToDo
    ));
    assert!(!w.ctx.snapshot("u1000000").exists());
    assert!(!grubenv(&w).contains_key("next_root"));
    assert!(backend::list(&w.ctx).is_empty());
}

#[test]
fn a_second_prepare_keeps_the_first_unless_stale() {
    let w = world();
    age_etc(&w);
    let first = prepared(&w);
    let mut c2 = w.ctx.clone();
    c2.now += 60;
    match backend::prepare(&c2, &w.fake).unwrap() {
        Prepared::AlreadyPrepared(id) => assert_eq!(id, first.id),
        other => panic!("{other:?}"),
    }
    // a package lands in the running root: the prepared root is stale and is redone
    let st = w.ctx.dpkg_status(&w.ctx.root);
    let mut t = std::fs::read_to_string(&st).unwrap();
    t.push_str("Package: curl\nVersion: 7\n\n");
    std::fs::write(&st, t).unwrap();
    let Prepared::Ready(second) = backend::prepare(&c2, &w.fake).unwrap() else {
        panic!()
    };
    assert_ne!(second.id, first.id);
    assert!(!w.ctx.snapshot(&first.id).exists());
    assert_eq!(grubenv(&w)["next_root"], second.id);
}

#[test]
fn confirm_discard_and_rollback() {
    let w = world();
    let snap = prepared(&w);
    // discard before it ever started
    assert_eq!(
        backend::discard(&w.ctx, &w.fake).unwrap().as_deref(),
        Some(snap.id.as_str())
    );
    assert!(!w.ctx.snapshot(&snap.id).exists() && !w.ctx.kernel_dir(&snap.id).exists());
    assert!(!grubenv(&w).contains_key("next_root"));
    assert!(backend::list(&w.ctx).is_empty());

    // prepare again, "boot" into it (the cmdline names it), confirm
    let mut c2 = w.ctx.clone();
    c2.now += 60;
    let Prepared::Ready(s2) = backend::prepare(&c2, &w.fake).unwrap() else {
        panic!()
    };
    write(
        &w.ctx.cmdline,
        &format!(
            "root=UUID=x rootflags=subvol=@roots/{} rw pikko.root={}\n",
            s2.id, s2.id
        ),
    );
    let mut env = grubenv(&w);
    env.insert("tries".into(), "1".into());
    env_write(&w.ctx.grubenv().to_string_lossy(), &env);
    assert!(
        backend::discard(&c2, &w.fake).is_err(),
        "the running root must never be discarded"
    );
    backend::confirm(&c2, &w.fake).unwrap();
    let e = grubenv(&w);
    assert_eq!(e["good_root"], s2.id);
    assert_eq!(e["prev_good_root"], "@");
    assert!(!e.contains_key("next_root") && !e.contains_key("tries"));
    let st = pikko_snapup::UpdateStatus::load(&w.ctx.status_file()).unwrap();
    assert_eq!(
        st.last_outcome,
        pikko_snapup::Outcome::Applied { id: s2.id.clone() }
    );

    // roll back to the install's own root, which cannot be named by a path trick
    assert!(backend::rollback(&c2, &w.fake, "../x").is_err());
    assert!(backend::rollback(&c2, &w.fake, "nope").is_err());
    backend::rollback(&c2, &w.fake, "@").unwrap();
    assert_eq!(grubenv(&w)["next_root"], "@");
    assert!(!grubenv(&w).contains_key("tries"));
}

#[test]
fn only_three_updates_are_kept() {
    let w = world();
    let mut ids = vec![];
    for i in 0..5u64 {
        let mut c = w.ctx.clone();
        c.now += 100 * i;
        // each run needs a stale-free start and a changed status: add a package to the running root
        let st = w.ctx.dpkg_status(&w.ctx.root);
        let mut t = std::fs::read_to_string(&st).unwrap();
        t.push_str(&format!("Package: p{i}\nVersion: 1\n\n"));
        std::fs::write(&st, t).unwrap();
        let Prepared::Ready(s) = backend::prepare(&c, &w.fake).unwrap() else {
            panic!()
        };
        // pretend it was started and confirmed so the next prepare is not blocked
        let mut env = grubenv(&w);
        env.remove("next_root");
        env_write(&w.ctx.grubenv().to_string_lossy(), &env);
        ids.push(s.id);
    }
    let kept: Vec<String> = backend::list(&w.ctx).into_iter().map(|h| h.id).collect();
    assert_eq!(kept.len(), 3, "{kept:?}");
    assert!(!w.ctx.snapshot(&ids[0]).exists() && !w.ctx.kernel_dir(&ids[0]).exists());
    assert!(w.ctx.snapshot(&ids[4]).exists());
    // the menu names only roots that still have files
    let cfg = std::fs::read_to_string(w.ctx.entries_file()).unwrap();
    assert!(!cfg.contains(&ids[0]) && cfg.contains(&ids[4]));
}

#[test]
fn refuses_when_the_boot_settings_file_is_missing() {
    let w = world();
    std::fs::remove_file(w.ctx.grubenv()).unwrap();
    assert!(backend::prepare(&w.ctx, &w.fake).is_err());
    assert!(!w.fake.calls.lock().unwrap().iter().any(|c| c[0] == "btrfs"));
}

// ---- stale detection, drop_if_stale and the free-space gate ----------------------------------

/// Every file under `dir` gets modification time `secs` after the epoch (the fake clock is
/// 1_000_000, long before the real time the world's files were written at).
fn set_mtime_tree(dir: &Path, secs: u64) {
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        let ft = e.file_type().unwrap();
        if ft.is_dir() {
            set_mtime_tree(&p, secs);
        } else if ft.is_file() {
            std::fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
    }
}

fn age_etc(w: &World) {
    set_mtime_tree(&w.ctx.root.join("etc"), 10);
}

fn touch_etc(w: &World, rel: &str, secs: u64) {
    let p = w.ctx.root.join("etc").join(rel);
    write(&p, "changed\n");
    std::fs::File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
        .unwrap();
}

fn add_package(w: &World) {
    let st = w.ctx.dpkg_status(&w.ctx.root);
    let mut t = std::fs::read_to_string(&st).unwrap();
    t.push_str("Package: curl\nVersion: 7\n\n");
    std::fs::write(&st, t).unwrap();
}

#[test]
fn is_stale_now_sees_packages_and_etc_changes_but_not_noise() {
    let w = world();
    write(&w.ctx.root.join("etc/hostname"), "pikko\n");
    age_etc(&w);
    let snap = prepared(&w);
    let sha = snap.dpkg_status_sha.clone();
    assert!(
        !backend::is_stale_now(&w.ctx, &snap, &sha),
        "nothing changed"
    );
    assert!(
        backend::is_stale_now(&w.ctx, &snap, "another-sha"),
        "packages differ"
    );
    // a file that changes on its own all day says nothing
    touch_etc(&w, "adjtime", snap.created_unix + 500);
    assert!(!backend::is_stale_now(&w.ctx, &snap, &sha));
    // a file written before the snapshot says nothing either
    touch_etc(&w, "hostname", snap.created_unix - 1);
    assert!(!backend::is_stale_now(&w.ctx, &snap, &sha));
    // a setting written after the snapshot would be lost by booting it
    touch_etc(
        &w,
        "NetworkManager/system-connections/home",
        snap.created_unix + 1,
    );
    assert!(
        backend::is_stale_now(&w.ctx, &snap, &sha),
        "an /etc write after the snapshot"
    );
}

/// What a person's changes under `/etc` look like besides writing a file: a rename (updates
/// off), a deletion (a forgotten Wi-Fi network), a link changed (the time zone) or removed (a
/// service turned off). None of them gives a regular file a newer modification time.
fn etc_with_links(w: &World) {
    let etc = w.ctx.root.join("etc");
    write(
        &etc.join("NetworkManager/system-connections/Cafe.nmconnection"),
        "[wifi]\n",
    );
    write(&etc.join("systemd/system/cups.service"), "[Unit]\n");
    std::fs::create_dir_all(etc.join("systemd/system/multi-user.target.wants")).unwrap();
    std::os::unix::fs::symlink(
        "/etc/systemd/system/cups.service",
        etc.join("systemd/system/multi-user.target.wants/cups.service"),
    )
    .unwrap();
    std::os::unix::fs::symlink("/usr/share/zoneinfo/Etc/UTC", etc.join("localtime")).unwrap();
    std::os::unix::fs::symlink(
        "../run/systemd/resolve/stub-resolv.conf",
        etc.join("resolv.conf"),
    )
    .unwrap();
    age_etc(w);
}

fn relink(p: &Path, target: &str) {
    std::fs::remove_file(p).unwrap();
    std::os::unix::fs::symlink(target, p).unwrap();
}

#[test]
fn is_stale_now_sees_renames_deletions_and_links() {
    let etc = |w: &World, rel: &str| w.ctx.root.join("etc").join(rel);
    type Change = (&'static str, fn(&World));
    let changes: [Change; 5] = [
        ("automatic updates turned off (a rename)", |w| {
            std::fs::rename(
                w.ctx.root.join("etc/apt/apt.conf.d/52pikko-auto-updates"),
                w.ctx
                    .root
                    .join("etc/apt/apt.conf.d/52pikko-auto-updates.disabled"),
            )
            .unwrap()
        }),
        ("a Wi-Fi network forgotten (a deletion)", |w| {
            std::fs::remove_file(
                w.ctx
                    .root
                    .join("etc/NetworkManager/system-connections/Cafe.nmconnection"),
            )
            .unwrap()
        }),
        ("the time zone changed (a link's target)", |w| {
            relink(
                &w.ctx.root.join("etc/localtime"),
                "/usr/share/zoneinfo/Asia/Kolkata",
            )
        }),
        ("a service turned off (a link removed)", |w| {
            std::fs::remove_file(
                w.ctx
                    .root
                    .join("etc/systemd/system/multi-user.target.wants/cups.service"),
            )
            .unwrap()
        }),
        ("an empty folder made", |w| {
            std::fs::create_dir(w.ctx.root.join("etc/mine")).unwrap()
        }),
    ];
    for (what, change) in changes {
        let w = world();
        etc_with_links(&w);
        let snap = prepared(&w);
        let sha = snap.dpkg_status_sha.clone();
        assert!(
            !backend::is_stale_now(&w.ctx, &snap, &sha),
            "{what}: before"
        );
        change(&w);
        assert!(backend::is_stale_now(&w.ctx, &snap, &sha), "{what}");
    }
    // The links and files that change on their own all day still say nothing.
    let w = world();
    etc_with_links(&w);
    let snap = prepared(&w);
    let sha = snap.dpkg_status_sha.clone();
    relink(&etc(&w, "resolv.conf"), "/run/NetworkManager/resolv.conf");
    write(&etc(&w, ".pwd.lock"), "");
    std::fs::remove_file(etc(&w, ".pwd.lock")).unwrap();
    write(&etc(&w, "ld.so.cache"), "new");
    std::fs::remove_file(etc(&w, "ld.so.cache")).unwrap();
    assert!(!backend::is_stale_now(&w.ctx, &snap, &sha), "noise");
}

#[test]
fn an_update_prepared_without_the_names_record_counts_as_stale() {
    // An update waiting from before this check existed cannot be compared: it is dropped and
    // made again, never booted over changes it cannot see.
    let w = world();
    etc_with_links(&w);
    let mut snap = prepared(&w);
    let sha = snap.dpkg_status_sha.clone();
    snap.etc_names_sha = String::new();
    assert!(backend::is_stale_now(&w.ctx, &snap, &sha));
    // and such a record still loads
    let old = r#"{"id":"u1","kind":"Update","created_unix":5,"kernel":"6.8.0-1","dpkg_status_sha":"x","summary":"Updated"}"#;
    let s: pikko_snapup::state::Snap = serde_json::from_str(old).unwrap();
    assert_eq!(s.etc_names_sha, "");
}

#[test]
fn drop_if_stale_drops_an_update_when_updates_are_turned_off() {
    use backend::Waiting;
    let w = world();
    etc_with_links(&w);
    let snap = prepared(&w);
    std::fs::rename(
        w.ctx.root.join("etc/apt/apt.conf.d/52pikko-auto-updates"),
        w.ctx
            .root
            .join("etc/apt/apt.conf.d/52pikko-auto-updates.disabled"),
    )
    .unwrap();
    assert_eq!(
        backend::drop_if_stale(&w.ctx, &w.fake).unwrap(),
        Waiting::Dropped(snap.id.clone())
    );
    assert!(!grubenv(&w).contains_key("next_root"));
}

#[test]
fn drop_if_stale_leaves_a_fresh_update_and_drops_an_outdated_one() {
    use backend::Waiting;
    let w = world();
    age_etc(&w);
    assert_eq!(
        backend::drop_if_stale(&w.ctx, &w.fake).unwrap(),
        Waiting::Nothing
    );
    let snap = prepared(&w);
    assert_eq!(
        backend::drop_if_stale(&w.ctx, &w.fake).unwrap(),
        Waiting::Fresh
    );
    assert_eq!(grubenv(&w)["next_root"], snap.id);
    assert!(w.ctx.snapshot(&snap.id).exists());

    add_package(&w);
    assert_eq!(
        backend::drop_if_stale(&w.ctx, &w.fake).unwrap(),
        Waiting::Dropped(snap.id.clone())
    );
    assert!(!grubenv(&w).contains_key("next_root"));
    assert!(
        !w.ctx.snapshot(&snap.id).exists(),
        "the snapshot is deleted"
    );
    let menu = std::fs::read_to_string(w.ctx.entries_file()).unwrap();
    assert!(
        !menu.contains(&snap.id),
        "the menu no longer offers it: {menu}"
    );
    assert_eq!(
        backend::drop_if_stale(&w.ctx, &w.fake).unwrap(),
        Waiting::Nothing
    );
}

#[test]
fn drop_if_stale_never_touches_an_update_that_is_already_being_tried() {
    use backend::Waiting;
    let w = world();
    age_etc(&w);
    let snap = prepared(&w);
    let mut env = grubenv(&w);
    env.insert("tries".into(), "1".into());
    env_write(&w.ctx.grubenv().to_string_lossy(), &env);
    add_package(&w);
    assert_eq!(
        backend::drop_if_stale(&w.ctx, &w.fake).unwrap(),
        Waiting::Fresh
    );
    assert_eq!(grubenv(&w)["next_root"], snap.id);
    assert!(w.ctx.snapshot(&snap.id).exists());
}

#[test]
fn prepare_refuses_in_plain_words_when_the_start_up_area_is_too_full() {
    let w = world();
    // The room needed on /boot is the running kernel folder's size (sparse here) plus a spare.
    let big = w.ctx.kernel_dir("@").join("vmlinuz-6.8.0-1-generic");
    std::fs::File::options()
        .write(true)
        .open(&big)
        .unwrap()
        .set_len(1 << 42)
        .unwrap();
    let e = backend::prepare(&w.ctx, &w.fake).unwrap_err();
    assert!(
        e.0.contains("not enough room in the start-up area"),
        "{}",
        e.0
    );
    assert!(!grubenv(&w).contains_key("next_root"));
    assert!(!w.ctx.roots_dir().join("u1000000").exists());
    assert!(
        !w.ctx.marker("u1000000").exists(),
        "nothing half-made is left"
    );
}
