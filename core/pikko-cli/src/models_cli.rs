//! `pikko models`: the screen-reading models and the image-capable list.

use pikko_agent::model::OPENROUTER_KEY;
use pikko_agent::models_cmd::{
    ReqwestGet, default_models_file, list_image_models, parse_key, read_models, set_model,
};
use pikko_agent::secrets::SecretStore;
use pikko_agent::text::strip_control;

fn key_present() -> bool {
    #[cfg(target_os = "macos")]
    let store = pikko_agent::secrets::MacKeychainStore;
    #[cfg(target_os = "linux")]
    let store = pikko_agent::secrets::KeyringStore;
    store
        .get(OPENROUTER_KEY)
        .is_some_and(|k| !k.trim().is_empty())
}

pub fn show() -> u8 {
    let Some(file) = default_models_file() else {
        eprintln!("I couldn't find your home folder.");
        return 1;
    };
    let models = match read_models(&file) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    match &models.cloud_vision_model {
        Some(m) => println!("cloud_vision_model  {}", strip_control(m, false)),
        None => println!(
            "cloud_vision_model  not chosen yet (choose with: pikko models set cloud_vision_model <id>)"
        ),
    }
    match &models.local_agent_model {
        Some(m) => println!("local_agent_model   {}", strip_control(m, false)),
        None => println!(
            "local_agent_model   not chosen yet (choose with: pikko models set local_agent_model <id>)"
        ),
    }
    if !key_present() {
        println!("Add your OpenRouter key in Settings to see which models can read images.");
        return 0;
    }
    let list = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt.block_on(list_image_models(&ReqwestGet, true)),
        Err(_) => Vec::new(),
    };
    if list.is_empty() {
        eprintln!("I couldn't reach OpenRouter.");
        return 0;
    }
    println!("Models that can read images:");
    for m in list {
        println!(
            "  {}  {}  ${} per token",
            strip_control(&m.id, false),
            strip_control(&m.name, false),
            strip_control(&m.prompt_price, false)
        );
    }
    0
}

pub fn set(key: &str, id: &str) -> u8 {
    let key = match parse_key(key) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let Some(file) = default_models_file() else {
        eprintln!("I couldn't find your home folder.");
        return 1;
    };
    match set_model(&file, key, id) {
        Ok(()) => {
            println!("Okay, {} is now {}.", key.name(), strip_control(id, false));
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
