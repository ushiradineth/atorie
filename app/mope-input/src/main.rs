//! mope-input: listens to the keyboard and/or mouse and writes one JSON line per event to stdout.
//!   mope-input.exe --kb | --mouse | --kb --mouse
//! Exits when stdin closes, so it cannot outlive mope.exe. Ctrl+Alt+F9 stops it.
//! See `.agents/plans/mope-v1.md` (unit 4).

use std::process::ExitCode;

struct Args {
    kb: bool,
    mouse: bool,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut out = Args {
        kb: false,
        mouse: false,
    };
    for arg in args {
        match arg.as_str() {
            "--kb" => out.kb = true,
            "--mouse" => out.mouse = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    if !out.kb && !out.mouse {
        return Err("choose --kb, --mouse or both".into());
    }
    Ok(out)
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(message) => {
            eprintln!("mope-input: {message}");
            return ExitCode::from(2);
        }
    };
    #[cfg(windows)]
    {
        match win::run(args.kb, args.mouse) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("mope-input: {message}");
                ExitCode::FAILURE
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        eprintln!("mope-input only runs on Windows");
        ExitCode::from(2)
    }
}

#[cfg(windows)]
mod win;

#[cfg(test)]
mod tests {
    use super::parse;

    fn p(v: &[&str]) -> Result<(bool, bool), String> {
        parse(v.iter().map(|s| s.to_string())).map(|a| (a.kb, a.mouse))
    }

    #[test]
    fn options() {
        assert_eq!(p(&["--kb"]), Ok((true, false)));
        assert_eq!(p(&["--mouse"]), Ok((false, true)));
        assert_eq!(p(&["--kb", "--mouse"]), Ok((true, true)));
        assert!(p(&[]).is_err());
        assert!(p(&["--kb", "--everything"]).is_err());
    }
}
