//! A qué se está jugando en este equipo.
//!
//! No se habla con ninguna tienda ni se pide ninguna cuenta: se leen las
//! listas de juegos instalados que Steam, Epic y Heroic dejan en disco y se
//! mira si alguno de los programas en marcha pertenece a uno de ellos. Lo que
//! esas listas no conocen se puede añadir a mano a partir de un programa
//! abierto.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
#[cfg(not(target_family = "wasm"))]
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// Lo más largo que puede ser el nombre de un juego.
pub const MAX_GAME_NAME: usize = 80;
/// Juegos que se pueden añadir a mano.
pub const MAX_MANUAL_GAMES: usize = 200;

/// Juego instalado por una tienda.
#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub name: String,
    /// Carpeta donde está instalado, ya normalizada.
    pub dir: String,
    /// Número del juego en Steam, si viene de ahí.
    pub steam: Option<String>,
}

/// Juego añadido a mano: cualquier programa con ese nombre de archivo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManualGame {
    pub name: String,
    pub exe: String,
}

/// Programa en marcha.
#[derive(Debug, Clone, Default)]
pub struct Proc {
    pub exe: Option<PathBuf>,
    pub cmd: Vec<String>,
    /// Cuándo arrancó, en milisegundos.
    pub started: u64,
}

/// Juego en marcha y desde cuándo.
#[derive(Debug, Clone, PartialEq)]
pub struct Playing {
    pub name: String,
    pub since: u64,
}

/// Deja un nombre de juego en una sola línea y dentro del límite.
pub fn clean_name(name: &str) -> Option<String> {
    let name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return None;
    }
    Some(name.chars().take(MAX_GAME_NAME).collect())
}

/// Ruta con barras normales y sin la unidad con la que Wine muestra el disco
/// de Linux (`Z:\home\…` es `/home/…`).
fn normal(path: &str) -> String {
    let path = path.replace('\\', "/");
    let path = match path.strip_prefix("Z:").or_else(|| path.strip_prefix("z:")) {
        Some(rest) if rest.starts_with('/') => rest.to_string(),
        _ => path,
    };
    let path = path.trim_end_matches('/').to_string();
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path
    }
}

fn inside(path: &str, dir: &str) -> bool {
    !dir.is_empty()
        && path
            .strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Nombre de archivo de un programa, sin distinguir mayúsculas ni el `.exe`.
fn exe_key(name: &str) -> String {
    let name = name.to_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_string()
}

impl Proc {
    /// Rutas por las que se reconoce el programa: la suya y, para los que
    /// corren bajo Wine o Proton, la del `.exe` con que se lanzó.
    fn paths(&self) -> Vec<String> {
        let mut paths = Vec::new();
        if let Some(exe) = &self.exe {
            paths.push(normal(&exe.to_string_lossy()));
        }
        if let Some(first) = self.cmd.first() {
            let first = normal(first);
            if first.contains('/') && !paths.contains(&first) {
                paths.push(first);
            }
        }
        paths
    }

    /// Número del juego si es el lanzador con que Steam envuelve cada juego.
    fn steam_app(&self) -> Option<&str> {
        if !self.cmd.iter().any(|a| a == "SteamLaunch") {
            return None;
        }
        self.cmd.iter().find_map(|a| a.strip_prefix("AppId="))
    }
}

/// El juego en marcha, si lo hay. Con varios a la vez, el abierto más tarde.
pub fn detect(installed: &[Installed], manual: &[ManualGame], procs: &[Proc]) -> Option<Playing> {
    let mut best: Option<Playing> = None;
    let mut found = |name: &str, since: u64| {
        if best.as_ref().is_none_or(|b| since > b.since) {
            best = Some(Playing {
                name: name.to_string(),
                since,
            });
        }
    };
    for proc in procs {
        let paths = proc.paths();
        // Lo añadido a mano manda: es lo que la persona ha elegido.
        let by_hand = manual.iter().find(|g| {
            let key = exe_key(&g.exe);
            paths.iter().any(|p| exe_key(file_name(p)) == key)
        });
        if let Some(game) = by_hand {
            found(&game.name, proc.started);
            continue;
        }
        let app = proc.steam_app();
        let game = installed.iter().find(|g| {
            (app.is_some() && g.steam.as_deref() == app) || paths.iter().any(|p| inside(p, &g.dir))
        });
        if let Some(game) = game {
            found(&game.name, proc.started);
        }
    }
    best
}

/// Programas abiertos entre los que elegir un juego a mano: uno por nombre de
/// archivo, sin los del sistema.
pub fn apps(procs: &[Proc]) -> Vec<String> {
    const SYSTEM: [&str; 8] = [
        "/usr/lib/",
        "/usr/libexec/",
        "/usr/sbin/",
        "/sbin/",
        "/lib/",
        "/system/",
        "c:/windows/",
        "/usr/share/",
    ];
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for proc in procs {
        for (i, path) in proc.paths().into_iter().enumerate() {
            let lower = path.to_lowercase();
            // De la orden con que se lanzó solo interesan los `.exe` de Wine:
            // muchos programas la reescriben con otras cosas.
            if SYSTEM.iter().any(|s| lower.starts_with(s)) || (i > 0 && !lower.ends_with(".exe")) {
                continue;
            }
            let name = file_name(&path);
            if !name.is_empty() && seen.insert(exe_key(name)) {
                out.push(name.to_string());
            }
        }
    }
    out.sort_by_key(|n| n.to_lowercase());
    out
}

/// Los programas en marcha de este equipo.
#[derive(Default)]
pub struct Watcher {
    #[cfg(not(target_family = "wasm"))]
    system: System,
}

#[cfg(target_family = "wasm")]
impl Watcher {
    /// El navegador no deja ver los programas del equipo.
    pub fn procs(&mut self) -> Vec<Proc> {
        Vec::new()
    }
}

#[cfg(not(target_family = "wasm"))]
impl Watcher {
    pub fn procs(&mut self) -> Vec<Proc> {
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::new()
                .with_exe(UpdateKind::OnlyIfNotSet)
                .with_cmd(UpdateKind::OnlyIfNotSet),
        );
        let me = sysinfo::get_current_pid().ok();
        self.system
            .processes()
            .iter()
            // En Linux cada hilo aparece como un programa más.
            .filter(|(pid, p)| Some(**pid) != me && p.thread_kind().is_none())
            .map(|(_, p)| Proc {
                exe: p.exe().map(Path::to_path_buf),
                cmd: p
                    .cmd()
                    .iter()
                    .take(16)
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect(),
                started: p.start_time().saturating_mul(1000),
            })
            .filter(|p| p.exe.is_some() || !p.cmd.is_empty())
            .collect()
    }
}

// ── Juegos instalados ───────────────────────────────────────────────────

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// Los juegos que las tiendas tienen instalados en este equipo.
pub fn installed() -> Vec<Installed> {
    if cfg!(target_family = "wasm") {
        return Vec::new();
    }
    let mut games = Vec::new();
    let mut libraries = HashSet::new();
    for root in steam_roots() {
        for library in steam_libraries(&root) {
            let apps = library.join("steamapps");
            // Varias rutas llevan a la misma carpeta por enlaces.
            let real = std::fs::canonicalize(&apps).unwrap_or_else(|_| apps.clone());
            if libraries.insert(real) {
                steam_games(&apps, &mut games);
            }
        }
    }
    for dir in epic_dirs() {
        epic_games(&dir, &mut games);
    }
    for file in legendary_files() {
        if let Ok(text) = std::fs::read_to_string(&file) {
            legendary_games(&text, &mut games);
        }
    }
    games
}

fn steam_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if cfg!(windows) {
        for var in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(dir) = std::env::var_os(var) {
                roots.push(PathBuf::from(dir).join("Steam"));
            }
        }
    } else if let Some(home) = home() {
        if cfg!(target_os = "macos") {
            roots.push(home.join("Library/Application Support/Steam"));
        } else {
            roots.push(home.join(".local/share/Steam"));
            roots.push(home.join(".steam/steam"));
            roots.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
            roots.push(home.join("snap/steam/common/.local/share/Steam"));
        }
    }
    roots
}

/// Las cadenas entre comillas de una línea de los archivos de Steam.
fn vdf_strings(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (&mut current, c) {
            (Some(text), '\\') => text.extend(chars.next()),
            (Some(_), '"') => out.extend(current.take()),
            (Some(text), c) => text.push(c),
            (None, '"') => current = Some(String::new()),
            (None, _) => {}
        }
    }
    out
}

/// Valor de una clave en uno de esos archivos, tal como aparece primero.
fn vdf_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let mut parts = vdf_strings(line);
        (parts.len() == 2 && parts[0].eq_ignore_ascii_case(key)).then(|| parts.remove(1))
    })
}

/// Las carpetas donde Steam guarda juegos: la suya y las que se añadan.
fn steam_libraries(root: &Path) -> Vec<PathBuf> {
    let mut libraries = vec![root.to_path_buf()];
    if let Ok(text) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
        for line in text.lines() {
            let parts = vdf_strings(line);
            if parts.len() == 2 && parts[0].eq_ignore_ascii_case("path") {
                libraries.push(PathBuf::from(&parts[1]));
            }
        }
    }
    libraries
}

/// Lo que Steam instala y no es un juego.
fn steam_tool(name: &str) -> bool {
    ["Steam Linux Runtime", "Proton", "Steamworks Common", "Steam Controller"]
        .iter()
        .any(|p| name.starts_with(p))
}

fn steam_game(text: &str, apps: &Path) -> Option<Installed> {
    let name = clean_name(&vdf_value(text, "name")?)?;
    let dir = vdf_value(text, "installdir")?;
    if steam_tool(&name) || dir.is_empty() {
        return None;
    }
    Some(Installed {
        name,
        dir: normal(&apps.join("common").join(dir).to_string_lossy()),
        steam: vdf_value(text, "appid"),
    })
}

fn steam_games(apps: &Path, games: &mut Vec<Installed>) {
    let Ok(entries) = std::fs::read_dir(apps) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("appmanifest_") || !name.ends_with(".acf") {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(entry.path()) {
            games.extend(steam_game(&text, apps));
        }
    }
}

fn epic_dirs() -> Vec<PathBuf> {
    let tail = "Epic/EpicGamesLauncher/Data/Manifests";
    if cfg!(windows) {
        std::env::var_os("ProgramData")
            .map(|d| vec![PathBuf::from(d).join(tail)])
            .unwrap_or_default()
    } else if cfg!(target_os = "macos") {
        home()
            .map(|h| vec![h.join("Library/Application Support").join(tail)])
            .unwrap_or_default()
    } else {
        Vec::new()
    }
}

fn epic_game(text: &str) -> Option<Installed> {
    let item: serde_json::Value = serde_json::from_str(text).ok()?;
    let dir = item.get("InstallLocation")?.as_str()?;
    Some(Installed {
        name: clean_name(item.get("DisplayName")?.as_str()?)?,
        dir: normal(dir),
        steam: None,
    })
    .filter(|g| !g.dir.is_empty())
}

fn epic_games(dir: &Path, games: &mut Vec<Installed>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.path().extension().is_some_and(|e| e == "item") {
            if let Ok(text) = std::fs::read_to_string(entry.path()) {
                games.extend(epic_game(&text));
            }
        }
    }
}

/// Heroic y Legendary, con los que se usa Epic en Linux, apuntan lo instalado
/// en un mismo formato.
fn legendary_files() -> Vec<PathBuf> {
    let Some(home) = home() else {
        return Vec::new();
    };
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    vec![
        config.join("heroic/legendaryConfig/legendary/installed.json"),
        config.join("legendary/installed.json"),
        home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic/legendaryConfig/legendary/installed.json"),
    ]
}

fn legendary_games(text: &str, games: &mut Vec<Installed>) {
    let Ok(serde_json::Value::Object(items)) = serde_json::from_str(text) else {
        return;
    };
    for item in items.values() {
        let name = item.get("title").and_then(|v| v.as_str()).and_then(clean_name);
        let dir = item.get("install_path").and_then(|v| v.as_str()).map(normal);
        if let (Some(name), Some(dir)) = (name, dir) {
            if !dir.is_empty() {
                games.push(Installed {
                    name,
                    dir,
                    steam: None,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(exe: &str, cmd: &[&str], started: u64) -> Proc {
        Proc {
            exe: (!exe.is_empty()).then(|| PathBuf::from(exe)),
            cmd: cmd.iter().map(|s| s.to_string()).collect(),
            started,
        }
    }

    fn library() -> Vec<Installed> {
        let manifest = "\"AppState\"\n{\n\t\"appid\"\t\t\"270110\"\n\t\"name\"\t\t\"Block Story\"\n\t\"installdir\"\t\t\"BlockStory\"\n}\n";
        let runtime = "\"AppState\"\n{\n\t\"appid\"\t\t\"1391110\"\n\t\"name\"\t\t\"Steam Linux Runtime 2.0 (soldier)\"\n\t\"installdir\"\t\t\"SteamLinuxRuntime_soldier\"\n}\n";
        let apps = Path::new("/home/ana/.local/share/Steam/steamapps");
        let mut games: Vec<Installed> = [manifest, runtime]
            .iter()
            .filter_map(|text| steam_game(text, apps))
            .collect();
        legendary_games(
            r#"{"abc": {"title": "Rocket League®", "install_path": "/home/ana/Games/Heroic/rocketleague"}}"#,
            &mut games,
        );
        games
    }

    #[test]
    fn lee_los_juegos_instalados() {
        let games = library();
        assert_eq!(games.len(), 2, "lo que no es un juego se deja fuera");
        assert_eq!(games[0].name, "Block Story");
        assert_eq!(games[0].dir, "/home/ana/.local/share/Steam/steamapps/common/BlockStory");
        assert_eq!(games[0].steam.as_deref(), Some("270110"));
        assert_eq!(games[1].name, "Rocket League®");
        assert_eq!(
            vdf_strings(r#"	"path"		"D:\\Juegos \"buenos\"""#),
            ["path", r#"D:\Juegos "buenos""#]
        );
        let epic = epic_game(r#"{"DisplayName": "Fortnite", "InstallLocation": "D:\\Epic\\Fortnite"}"#);
        assert_eq!(epic.unwrap().name, "Fortnite");
    }

    #[test]
    fn reconoce_el_juego_en_marcha() {
        let games = library();
        let idle = [
            proc("/usr/bin/bash", &["bash"], 5),
            proc("/usr/bin/nautilus", &["nautilus", "/home/ana/.local/share/Steam/steamapps/common/BlockStory"], 6),
        ];
        assert_eq!(detect(&games, &[], &idle), None);

        // Juego nativo: el programa está dentro de la carpeta del juego.
        let native = [proc(
            "/home/ana/.local/share/Steam/steamapps/common/BlockStory/BlockStory.x86_64",
            &["./BlockStory.x86_64"],
            10,
        )];
        let playing = detect(&games, &[], &native).unwrap();
        assert_eq!((playing.name.as_str(), playing.since), ("Block Story", 10));

        // Carpetas que solo se parecen no cuentan.
        let near = [proc(
            "/home/ana/.local/share/Steam/steamapps/common/BlockStoryEditor/editor",
            &[],
            10,
        )];
        assert_eq!(detect(&games, &[], &near), None);

        // Bajo Proton el programa es Wine y la ruta llega al estilo de Windows.
        let proton = [proc(
            "/usr/bin/wine64-preloader",
            &[r"Z:\home\ana\Games\Heroic\rocketleague\Binaries\Win64\RocketLeague.exe"],
            20,
        )];
        assert_eq!(detect(&games, &[], &proton).unwrap().name, "Rocket League®");

        // El lanzador de Steam dice qué juego envuelve.
        let reaper = [proc(
            "/home/ana/.local/share/Steam/ubuntu12_32/reaper",
            &["reaper", "SteamLaunch", "AppId=270110", "--", "juego"],
            30,
        )];
        assert_eq!(detect(&games, &[], &reaper).unwrap().name, "Block Story");
        let tool = [proc("", &["reaper", "SteamLaunch", "AppId=1391110"], 30)];
        assert_eq!(detect(&games, &[], &tool), None);

        // Con dos abiertos, el más reciente.
        let both = [native[0].clone(), proton[0].clone()];
        assert_eq!(detect(&games, &[], &both).unwrap().name, "Rocket League®");
    }

    #[test]
    fn juegos_a_mano_y_programas_abiertos() {
        let manual = [ManualGame {
            name: "Minecraft".into(),
            exe: "Minecraft.exe".into(),
        }];
        let procs = [
            proc("/opt/minecraft/minecraft", &["/opt/minecraft/minecraft"], 7),
            proc("/usr/lib/systemd/systemd", &[], 1),
            proc("/usr/bin/firefox", &["firefox"], 2),
            proc("/usr/bin/firefox", &["firefox", "-contentproc"], 3),
            proc("/opt/app/browser", &["/opt/app/browser 10 tab"], 4),
            proc("/usr/bin/wine64-preloader", &[r"C:\Juegos\Hades.exe"], 5),
        ];
        assert_eq!(detect(&[], &manual, &procs).unwrap().name, "Minecraft");
        assert_eq!(apps(&procs), ["browser", "firefox", "Hades.exe", "minecraft", "wine64-preloader"]);
        assert_eq!(clean_name("  Un\njuego \t raro  ").as_deref(), Some("Un juego raro"));
        assert_eq!(clean_name(" \n "), None);
        assert_eq!(clean_name(&"x".repeat(200)).unwrap().chars().count(), MAX_GAME_NAME);
    }
}
