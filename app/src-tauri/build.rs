use std::{env, fs};

fn main() {
    // Las actualizaciones automáticas solo se activan en las versiones que
    // publica GitHub: hace falta la clave pública con la que se comprueban
    // (en `tauri.release.conf.json`) y saber de qué repositorio se descargan.
    println!("cargo:rerun-if-changed=tauri.release.conf.json");
    // Los iconos van dentro del programa: si cambian, hay que recompilarlo.
    println!("cargo:rerun-if-changed=icons");
    println!("cargo:rerun-if-env-changed=FRIENDZZ_UPDATE_URL");
    println!("cargo:rerun-if-env-changed=GITHUB_REPOSITORY");
    let key = fs::read_to_string("tauri.release.conf.json")
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|conf| Some(conf["plugins"]["updater"]["pubkey"].as_str()?.to_string()))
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
    // En el paquete .deb, el FFmpeg propio va en una carpeta aparte de las
    // bibliotecas del sistema; aquí se le dice al programa dónde buscarlo.
    // Con la forma antigua de anotarlo vale también para lo que esas
    // bibliotecas cargan a su vez.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg=-Wl,--disable-new-dtags,-rpath,$ORIGIN/../lib/friendzz");
    }
    tauri_build::build()
}
