//! Windows Wi-Fi profiles to NetworkManager settings.

use pikko_import::wifi::{Skip, Val, to_settings};

fn profile(auth: &str, key: Option<&str>) -> String {
    let key = key
        .map(|k| format!("<sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{k}</keyMaterial></sharedKey>"))
        .unwrap_or_default();
    format!(
        r#"<?xml version="1.0"?><WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1"><name>Home &amp; Garden</name><SSIDConfig><SSID><hex>486F6D65</hex><name>Home</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{auth}</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption>{key}</security></MSM></WLANProfile>"#
    )
}

#[test]
fn wifi_added_with_user_permission_only() {
    let s = to_settings(&profile("WPA2PSK", None), false, "asha", "u-1").unwrap();
    assert_eq!(
        s["connection"]["permissions"],
        Val::StrList(vec!["user:asha:".into()])
    );
    assert_eq!(s["802-11-wireless"]["ssid"], Val::Bytes(b"Home".to_vec()));
}

#[test]
fn password_is_used_only_when_ticked() {
    let with = to_settings(
        &profile("WPA2PSK", Some("s3cret pass")),
        true,
        "asha",
        "u-2",
    )
    .unwrap();
    assert_eq!(
        with["802-11-wireless-security"]["psk"],
        Val::Str("s3cret pass".into())
    );
    let without = to_settings(&profile("WPA2PSK", None), false, "asha", "u-3").unwrap();
    assert!(
        without
            .get("802-11-wireless-security")
            .is_none_or(|s| !s.contains_key("psk"))
    );
    // A key in a profile whose password was not ticked is refused outright.
    assert_eq!(
        to_settings(&profile("WPA2PSK", Some("x")), false, "asha", "u-4").unwrap_err(),
        Skip::UnexpectedKey
    );
}

#[test]
fn work_or_school_networks_are_not_brought() {
    let xml = profile("WPA2", None).replace("<useOneX>false</useOneX>", "<useOneX>true</useOneX>");
    assert_eq!(
        to_settings(&xml, false, "asha", "u-5").unwrap_err(),
        Skip::Enterprise
    );
}

#[test]
fn a_profile_value_never_shows_in_debug_output() {
    let s = to_settings(
        &profile("WPA2PSK", Some("s3cret pass")),
        true,
        "asha",
        "u-6",
    )
    .unwrap();
    assert!(!format!("{s:?}").contains("s3cret"));
}
