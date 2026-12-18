use pikko_webapps::*;
use std::path::Path;
use std::process::Command;

const FF: &str = "/usr/bin/firefox";

fn ok(name: &str, url: &str) -> WebApp {
    validate(name, url).unwrap_or_else(|e| panic!("{url}: {e}"))
}

#[test]
fn http_javascript_file_and_ip_hosts_refused() {
    for u in [
        "http://example.com",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,hi",
        "ftp://example.com",
        "//example.com",
        "example.com",
        "https://localhost/",
        "https://intranet/",
        "https://127.0.0.1/",
        "https://10.0.0.1/x",
        "https://[::1]/",
        "https://1.2.3.4./",
        "https://.example.com/",
        "https://example..com/",
        "https://exa mple.com/",
        "https://exämple.com/",
        "",
    ] {
        assert!(validate("X", u).is_err(), "should refuse {u:?}");
    }
    assert!(validate("X", "https://example.com").is_ok());
    assert!(validate("X", "HTTPS://Example.COM/a?b=1#c").is_ok());
}

#[test]
fn userinfo_and_odd_port_refused() {
    for u in [
        "https://user@example.com/",
        "https://user:pw@example.com/",
        "https://example.com:8443/",
        "https://example.com:80/",
        "https://example.com:/x",
        "https://example.com@evil.com/",
    ] {
        assert!(validate("X", u).is_err(), "should refuse {u}");
    }
    assert!(validate("X", "https://example.com:443/x").is_ok());
}

#[test]
fn exec_quotes_the_url() {
    let app = ok("Docs", "https://example.com/a%20b?x=1&y=2");
    let e = desktop_entry(&app, Path::new(FF));
    assert!(
        e.contains("Exec=/usr/bin/firefox --new-window \"https://example.com/a%%20b?x=1&y=2\"\n"),
        "{e}"
    );
    assert!(e.contains("Type=Application\n"));
    assert!(e.contains("Name=Docs\n"));
    assert!(e.contains("Icon=pikko-web-letter\n"));
    assert!(e.contains("X-Pikko-WebApp=true\n"));
    assert!(e.contains(&format!("StartupWMClass={}\n", app.id)));
}

#[test]
fn url_with_spaces_or_newlines_refused() {
    for u in [
        "https://example.com/a b",
        "https://example.com/a\nExec=evil",
        "https://example.com/a\rb",
        "https://example.com/a\tb",
        "https://example.com/\"quoted",
        "https://example.com/back\\slash",
        "https://example.com/`tick`",
        "https://example.com/$(x)",
        "https://example.com/\u{0}",
        " https://example.com/ x",
    ] {
        assert!(validate("X", u).is_err(), "should refuse {u:?}");
    }
}

#[test]
fn name_rules() {
    assert!(validate("", "https://example.com").is_err());
    assert!(validate("\u{1}\n\t", "https://example.com").is_err());
    assert!(validate(&"a".repeat(41), "https://example.com").is_err());
    assert!(validate(&"a".repeat(40), "https://example.com").is_ok());
    let a = ok("My\nApp\u{7}", "https://example.com");
    assert_eq!(a.name, "MyApp");
    assert_eq!(a.id, "pikko-web-myapp");
    assert_eq!(
        ok("Mail & Cal!", "https://example.com").id,
        "pikko-web-mail-cal"
    );
}

#[test]
fn tamil_name_gets_hash_id() {
    let a = ok("தமிழ் செய்தி", "https://example.com");
    assert!(a.id.starts_with("pikko-web-"));
    let tail = &a.id["pikko-web-".len()..];
    assert_eq!(tail.len(), 8, "{}", a.id);
    assert!(tail.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(a.id, ok("தமிழ் செய்தி", "https://other.example.org").id);
    assert_ne!(a.id, ok("தமிழ்", "https://example.com").id);
    assert_eq!(a.name, "தமிழ் செய்தி");
}

#[test]
fn write_never_overwrites_foreign_file() {
    let d = tempfile::tempdir().unwrap();
    let app = ok("Docs", "https://example.com");
    let foreign = d.path().join(format!("{}.desktop", app.id));
    std::fs::write(
        &foreign,
        "[Desktop Entry]\nType=Application\nName=Mine\nExec=true\n",
    )
    .unwrap();
    assert!(write(d.path(), &app, Path::new(FF)).is_err());
    assert!(
        std::fs::read_to_string(&foreign)
            .unwrap()
            .contains("Name=Mine")
    );
    // our own file can be rewritten
    let d2 = tempfile::tempdir().unwrap();
    let p = write(d2.path(), &app, Path::new(FF)).unwrap();
    assert_eq!(p, d2.path().join(format!("{}.desktop", app.id)));
    let app2 = ok("Docs", "https://example.org/new");
    write(d2.path(), &app2, Path::new(FF)).unwrap();
    assert_eq!(list(d2.path()), vec![app2]);
}

#[test]
fn write_creates_missing_dir_and_list_round_trips() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("a/b");
    let x = ok("Zed \\ Notes", "https://z.example.com/p%20q");
    let y = ok("Alpha", "https://a.example.com/");
    write(&dir, &x, Path::new(FF)).unwrap();
    write(&dir, &y, Path::new(FF)).unwrap();
    std::fs::write(dir.join("other.desktop"), "[Desktop Entry]\nName=Other\n").unwrap();
    assert_eq!(list(&dir), vec![y, x]);
    assert!(list(&d.path().join("missing")).is_empty());
}

#[test]
fn remove_only_removes_files_with_the_key() {
    let d = tempfile::tempdir().unwrap();
    let app = ok("Docs", "https://example.com");
    write(d.path(), &app, Path::new(FF)).unwrap();
    remove(d.path(), &app.id).unwrap();
    assert!(!d.path().join(format!("{}.desktop", app.id)).exists());
    // foreign file with a pikko-web- name stays
    let f = d.path().join("pikko-web-foreign.desktop");
    std::fs::write(&f, "[Desktop Entry]\nName=F\nExec=true\nType=Application\n").unwrap();
    assert!(remove(d.path(), "pikko-web-foreign").is_err());
    assert!(f.exists());
    // ids that are not ours, or that climb out, are refused
    assert!(remove(d.path(), "../x").is_err());
    assert!(remove(d.path(), "firefox").is_err());
    assert!(remove(d.path(), "pikko-web-missing").is_err());
}

#[test]
fn find_browser_returns_an_existing_known_path() {
    if let Some(p) = find_browser() {
        assert!(p.exists());
        assert!(p == Path::new("/usr/bin/firefox") || p == Path::new("/snap/bin/firefox"));
    }
}

#[test]
fn desktop_file_validates() {
    let d = tempfile::tempdir().unwrap();
    let app = ok("Docs \"Pro\"", "https://example.com/a%20b?x=1&y=2");
    let p = write(d.path(), &app, Path::new(FF)).unwrap();
    let out = match Command::new("desktop-file-validate").arg(&p).output() {
        Ok(o) => o,
        Err(_) if cfg!(not(target_os = "linux")) => {
            eprintln!("desktop-file-validate not installed here; checked in the rig run");
            return;
        }
        Err(e) => panic!("desktop-file-validate missing in the rig: {e}"),
    };
    assert!(
        out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn icon_file_is_valid_svg_and_named_in_the_entry() {
    let svg_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/pikko-web-letter.svg");
    let svg = std::fs::read_to_string(&svg_path).unwrap();
    // well-formedness: balanced tags, a single svg root
    let mut stack: Vec<String> = Vec::new();
    let mut rest = svg.as_str();
    let mut roots = 0;
    while let Some(i) = rest.find('<') {
        let j = rest[i..].find('>').expect("unterminated tag") + i;
        let tag = &rest[i + 1..j];
        rest = &rest[j + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            assert_eq!(
                stack.pop().as_deref(),
                Some(name.trim()),
                "mismatched close"
            );
        } else {
            let name = tag
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap();
            if stack.is_empty() {
                roots += 1;
                assert_eq!(name, "svg");
            }
            if !tag.ends_with('/') {
                stack.push(name.to_string());
            }
        }
    }
    assert!(stack.is_empty(), "unclosed: {stack:?}");
    assert_eq!(roots, 1);
    let lower = svg.to_lowercase();
    for bad in [
        "<script",
        "javascript:",
        "http://",
        "https://",
        "xlink:href",
        "<image",
        "<foreignobject",
        "<use",
        " on",
        "<style",
        "url(",
    ] {
        let hits = lower.matches(bad).count();
        let allowed = if bad == "http://" { 1 } else { 0 }; // the svg namespace
        assert!(hits <= allowed, "svg contains {bad}");
    }
    assert!(lower.contains("#8fb0ff") && lower.contains("#0e1116"));
    // file stem equals Icon=
    let e = desktop_entry(&ok("Docs", "https://example.com"), Path::new(FF));
    let icon = e.lines().find_map(|l| l.strip_prefix("Icon=")).unwrap();
    assert_eq!(svg_path.file_stem().unwrap().to_str().unwrap(), icon);
}
