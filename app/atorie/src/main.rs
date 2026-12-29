//! atorie: the desktop side of Atorie. Serves the overlay and panel, keeps settings, and relays them.
//! It contains no input code; see `docs/plans/atorie-v1.md`.

mod app;
mod child;
mod config;
mod export;
mod protocol;
mod server;
mod settings;
mod tracking;
mod voice;

use app::App;
use directories::ProjectDirs;
use std::io::ErrorKind;
use std::process::ExitCode;
use std::sync::Arc;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> ExitCode {
    let port = match parse_port(std::env::args().skip(1)) {
        Ok(port) => port,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    // The second folder is the one used under the app's old name, Mope.
    let (Some(dirs), Some(old_dirs)) = (
        ProjectDirs::from("", "", "atorie"),
        ProjectDirs::from("", "", "mope"),
    ) else {
        eprintln!("could not find a settings folder for this user");
        return ExitCode::FAILURE;
    };
    let dir = dirs.config_dir().to_path_buf();
    let settings = settings::import_old(old_dirs.config_dir(), &dir);
    let settings = match settings.and_then(|()| settings::open(&dir)) {
        Ok(settings) => settings,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    let token = settings.token.clone();

    let listener = match TcpListener::bind(("127.0.0.1", port)).await {
        Ok(listener) => listener,
        Err(e) if e.kind() == ErrorKind::AddrInUse => {
            eprintln!(
                "port {} is already in use. Close the other program using it, then start Atorie again.",
                port
            );
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("could not open port {}: {e}", port);
            return ExitCode::FAILURE;
        }
    };

    let mut app = App::new(settings, dir.join(settings::FILE_NAME), input_program());
    app.port = port;
    let app = Arc::new(app);
    let base = format!("http://127.0.0.1:{}", port);
    println!("Overlay (OBS Browser Source): {base}/?stream&token={token}");
    println!("Panel (OBS Custom Browser Dock): {base}/panel?token={token}");

    if let Err(e) = axum::serve(listener, server::router(app)).await {
        eprintln!("server stopped: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// `atorie-input` sits next to `atorie.exe`.
fn input_program() -> std::path::PathBuf {
    let name = if cfg!(windows) {
        "atorie-input.exe"
    } else {
        "atorie-input"
    };
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .unwrap_or_else(|| name.into())
}

fn parse_port(args: impl IntoIterator<Item = String>) -> Result<u16, &'static str> {
    let mut args = args.into_iter();
    match args.next().as_deref() {
        None => Ok(server::PORT),
        Some("--port") => {
            let port = args
                .next()
                .and_then(|s| s.parse::<u16>().ok())
                .filter(|p| *p != 0)
                .ok_or("usage: atorie [--port 1..65535]")?;
            if args.next().is_some() {
                return Err("usage: atorie [--port 1..65535]");
            }
            Ok(port)
        }
        _ => Err("usage: atorie [--port 1..65535]"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn port_argument_is_bounded_and_defaults_to_4747() {
        let parse = |args: &[&str]| parse_port(args.iter().map(|s| s.to_string()));
        assert_eq!(parse(&[]), Ok(4747));
        assert_eq!(parse(&["--port", "14747"]), Ok(14747));
        for args in [
            vec!["--port"],
            vec!["--port", "0"],
            vec!["--port", "65536"],
            vec!["--port", "x"],
            vec!["--port", "1234", "extra"],
            vec!["--unknown"],
        ] {
            assert!(parse(&args).is_err());
        }
    }
}
