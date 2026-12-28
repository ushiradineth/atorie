//! mope: the desktop side of Mope. Serves the overlay and panel, keeps settings, and relays them.
//! It contains no input code; see `.agents/plans/mope-v1.md`.

mod app;
mod config;
mod export;
mod protocol;
mod server;
mod settings;
mod tracking;

use app::App;
use directories::ProjectDirs;
use std::io::ErrorKind;
use std::process::ExitCode;
use std::sync::Arc;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> ExitCode {
    let Some(dirs) = ProjectDirs::from("", "", "mope") else {
        eprintln!("could not find a settings folder for this user");
        return ExitCode::FAILURE;
    };
    let dir = dirs.config_dir().to_path_buf();
    let settings = match settings::open(&dir) {
        Ok(settings) => settings,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    let token = settings.token.clone();

    let listener = match TcpListener::bind(("127.0.0.1", server::PORT)).await {
        Ok(listener) => listener,
        Err(e) if e.kind() == ErrorKind::AddrInUse => {
            eprintln!(
                "port {} is already in use. Close the other program using it, then start mope again.",
                server::PORT
            );
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("could not open port {}: {e}", server::PORT);
            return ExitCode::FAILURE;
        }
    };

    let app = Arc::new(App::new(
        settings,
        dir.join(settings::FILE_NAME),
        input_program(),
    ));
    let base = format!("http://127.0.0.1:{}", server::PORT);
    println!("Overlay (OBS Browser Source): {base}/?stream&token={token}");
    println!("Panel (OBS Custom Browser Dock): {base}/panel?token={token}");

    if let Err(e) = axum::serve(listener, server::router(app)).await {
        eprintln!("server stopped: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// `mope-input` sits next to `mope.exe`.
fn input_program() -> std::path::PathBuf {
    let name = if cfg!(windows) {
        "mope-input.exe"
    } else {
        "mope-input"
    };
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .unwrap_or_else(|| name.into())
}
