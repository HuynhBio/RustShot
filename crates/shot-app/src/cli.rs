//! Zero-dependency manual CLI argument parser (no `clap`, no `core::fmt`).

use shot_core::fmt_ascii::parse_u32_ascii;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Gui,
    Full,
    Screen { index: usize },
    Help,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliOptions {
    pub command: Command,
    pub path: Option<String>,
    pub delay_ms: u32,
    pub clipboard: bool,
    pub raw_stdout: bool,
    pub accept_on_select: bool,
    pub last_region: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliError {
    MissingValue,
    InvalidNumber,
    UnknownArg,
}

impl CliError {
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::MissingValue => b"error: missing value for option\n",
            Self::InvalidNumber => b"error: invalid numeric argument\n",
            Self::UnknownArg => b"error: unknown argument (use -h for help)\n",
        }
    }
}

pub const USAGE_BYTES: &[u8] = b"\
Usage: shot-app [gui | full | screen [index]] [OPTIONS]

Commands:
  gui               Interactive capture overlay
  full              Capture entire virtual desktop (all monitors)
  screen [index]    Capture a single monitor by 0-based index (default: 0)

Options:
  -p, --path <file>     Save PNG to file path
  -d, --delay <ms>      Delay before capture in milliseconds
  -c, --clipboard       Copy PNG to clipboard (Phase 4)
  -r, --raw             Write raw PNG bytes to stdout
  --accept-on-select    Accept selection immediately on mouse release
  --last-region         Restore the previous selection rectangle
  -h, --help            Show this help message
";

/// Parses CLI arguments (excluding `argv[0]`).
pub fn parse_args<S: AsRef<str>>(args: &[S]) -> Result<CliOptions, CliError> {
    let mut command: Option<Command> = None;
    let mut path: Option<String> = None;
    let mut delay_ms: u32 = 0;
    let mut clipboard = false;
    let mut raw_stdout = false;
    let mut accept_on_select = false;
    let mut last_region = false;

    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_ref();
        match arg {
            "-h" | "--help" => {
                return Ok(CliOptions {
                    command: Command::Help,
                    path: None,
                    delay_ms: 0,
                    clipboard: false,
                    raw_stdout: false,
                    accept_on_select: false,
                    last_region: false,
                });
            }
            "gui" if command.is_none() => {
                command = Some(Command::Gui);
            }
            "full" if command.is_none() => {
                command = Some(Command::Full);
            }
            "screen" if command.is_none() => {
                let mut idx = 0usize;
                if let Some(next) = args.get(i + 1) {
                    if let Some(parsed) = parse_u32_ascii(next.as_ref().as_bytes()) {
                        idx = parsed as usize;
                        i += 1;
                    }
                }
                command = Some(Command::Screen { index: idx });
            }
            "-p" | "--path" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?;
                path = Some(val.as_ref().to_owned());
                i += 1;
            }
            "-d" | "--delay" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?;
                delay_ms = parse_u32_ascii(val.as_ref().as_bytes()).ok_or(CliError::InvalidNumber)?;
                i += 1;
            }
            "-n" | "--number" => {
                let val = args.get(i + 1).ok_or(CliError::MissingValue)?;
                let idx =
                    parse_u32_ascii(val.as_ref().as_bytes()).ok_or(CliError::InvalidNumber)? as usize;
                command = Some(Command::Screen { index: idx });
                i += 1;
            }
            "-c" | "--clipboard" => {
                clipboard = true;
            }
            "-r" | "--raw" => {
                raw_stdout = true;
            }
            "--accept-on-select" => {
                accept_on_select = true;
            }
            "--last-region" => {
                last_region = true;
            }
            _ => return Err(CliError::UnknownArg),
        }
        i += 1;
    }

    Ok(CliOptions {
        command: command.unwrap_or(Command::Gui),
        path,
        delay_ms,
        clipboard,
        raw_stdout,
        accept_on_select,
        last_region,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_gui() {
        let empty: [&str; 0] = [];
        let opts = parse_args(&empty).unwrap();
        assert_eq!(opts.command, Command::Gui);
        assert_eq!(opts.path, None);
        assert_eq!(opts.delay_ms, 0);
        assert!(!opts.clipboard);
        assert!(!opts.raw_stdout);
    }

    #[test]
    fn parses_full_with_path_and_delay() {
        let opts = parse_args(&["full", "-p", "out.png", "-d", "250"]).unwrap();
        assert_eq!(opts.command, Command::Full);
        assert_eq!(opts.path.as_deref(), Some("out.png"));
        assert_eq!(opts.delay_ms, 250);
    }

    #[test]
    fn parses_screen_with_index_and_raw() {
        let opts = parse_args(&["screen", "1", "-r"]).unwrap();
        assert_eq!(opts.command, Command::Screen { index: 1 });
        assert!(opts.raw_stdout);
    }

    #[test]
    fn rejects_invalid_delay_and_missing_path() {
        assert_eq!(parse_args(&["full", "-d", "abc"]), Err(CliError::InvalidNumber));
        assert_eq!(parse_args(&["full", "-p"]), Err(CliError::MissingValue));
        assert_eq!(parse_args(&["--bogus"]), Err(CliError::UnknownArg));
    }

    #[test]
    fn parses_gui_phase2_flags() {
        let opts = parse_args(&["gui", "--accept-on-select", "--last-region", "-p", "sel.png"]).unwrap();
        assert_eq!(opts.command, Command::Gui);
        assert!(opts.accept_on_select);
        assert!(opts.last_region);
        assert_eq!(opts.path.as_deref(), Some("sel.png"));
    }
}

