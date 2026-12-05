use std::{env, fs};

fn main() {
    // Las actualizaciones automáticas solo se activan en las versiones que
    // publica GitHub: hace falta la clave pública con la que se comprueban
    // (`updater.pub`) y saber de qué repositorio se descargan.
    println!("cargo:rerun-if-changed=updater.pub");
    println!("cargo:rerun-if-env-changed=FRIENDZZ_UPDATE_URL");
    println!("cargo:rerun-if-env-changed=GITHUB_REPOSITORY");
    let key = fs::read_to_string("updater.pub")
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty());
    let url = env::var("FRIENDZZ_UPDATE_URL").ok().or_else(|| {
        let repo = env::var("GITHUB_REPOSITORY").ok()?;
        Some(format!(
            "https://github.com/{repo}/releases/latest/download/latest.json"
        ))
    });
    if let (Some(key), Some(url)) = (key, url) {
        println!("cargo:rustc-env=FRIENDZZ_UPDATE_PUBKEY={key}");
        println!("cargo:rustc-env=FRIENDZZ_UPDATE_URL={url}");
    }
    tauri_build::build()
}
