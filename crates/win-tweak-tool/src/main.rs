use std::env;
use std::process;

/// Decides whether the unified executable should launch the GUI or dispatch to the CLI.
///
/// - Empty arguments (or only `argv[0]`) launch the GUI.
/// - Otherwise, the GUI is launched only when every argument after `argv[0]` is one of
///   `--gui`, `-g`, or `--restore-session`, and at least one `--gui` or `-g` flag is present.
/// - All other invocations (including `--gui` mixed with any CLI or unknown flag) route to the CLI.
pub(crate) fn should_launch_gui(args: &[String]) -> bool {
    if args.len() <= 1 {
        return true;
    }

    let tail = &args[1..];
    let has_gui_flag = tail.iter().any(|a| matches!(a.as_str(), "--gui" | "-g"));
    let all_gui_only = tail
        .iter()
        .all(|a| matches!(a.as_str(), "--gui" | "-g" | "--restore-session"));

    has_gui_flag && all_gui_only
}

/// Decides whether the GUI launch should attempt to restore a pre-elevation session.
pub(crate) fn should_restore_gui_session(args: &[String]) -> bool {
    should_launch_gui(args) && args.iter().skip(1).any(|a| a == "--restore-session")
}

fn main() {
    let args: Vec<String> = env::args().collect();

    if should_launch_gui(&args) {
        let restore_session = should_restore_gui_session(&args);
        if let Err(e) = win_tweak_gui::run_gui(restore_session) {
            eprintln!("Failed to launch GUI: {}", e);
            process::exit(1);
        }
    } else {
        let code = win_tweak_cli::run_cli();
        process::exit(code);
    }
}

#[cfg(test)]
mod tests {
    use super::{should_launch_gui, should_restore_gui_session};

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn empty_or_binary_only_launches_gui() {
        assert!(should_launch_gui(&[]));
        assert!(should_launch_gui(&args(&["win-tweak-tool.exe"])));
        assert!(!should_restore_gui_session(&[]));
        assert!(!should_restore_gui_session(&args(&["win-tweak-tool.exe"])));
    }

    #[test]
    fn explicit_gui_flags_launch_gui() {
        assert!(should_launch_gui(&args(&["win-tweak-tool.exe", "--gui"])));
        assert!(should_launch_gui(&args(&["win-tweak-tool.exe", "-g"])));
        assert!(!should_restore_gui_session(&args(&[
            "win-tweak-tool.exe",
            "--gui"
        ])));
        assert!(!should_restore_gui_session(&args(&[
            "win-tweak-tool.exe",
            "-g"
        ])));
    }

    #[test]
    fn restore_session_flag_routes_to_gui_restore_only_with_gui_flag() {
        let gui_restore = args(&["win-tweak-tool.exe", "--gui", "--restore-session"]);
        assert!(should_launch_gui(&gui_restore));
        assert!(should_restore_gui_session(&gui_restore));

        let short_gui_restore = args(&["win-tweak-tool.exe", "-g", "--restore-session"]);
        assert!(should_launch_gui(&short_gui_restore));
        assert!(should_restore_gui_session(&short_gui_restore));

        let restore_only = args(&["win-tweak-tool.exe", "--restore-session"]);
        assert!(!should_launch_gui(&restore_only));
        assert!(!should_restore_gui_session(&restore_only));

        let restore_with_help =
            args(&["win-tweak-tool.exe", "--gui", "--restore-session", "--help"]);
        assert!(!should_launch_gui(&restore_with_help));
        assert!(!should_restore_gui_session(&restore_with_help));
    }

    #[test]
    fn plan_help_and_version_override_gui_flags() {
        for flag in ["--help", "-h", "--version", "-V", "--plan"] {
            assert!(
                !should_launch_gui(&args(&["win-tweak-tool.exe", flag])),
                "flag {flag} alone must route to CLI"
            );
            assert!(
                !should_launch_gui(&args(&["win-tweak-tool.exe", "--gui", flag])),
                "--gui with {flag} must route to CLI"
            );
            assert!(
                !should_launch_gui(&args(&["win-tweak-tool.exe", "-g", flag])),
                "-g with {flag} must route to CLI"
            );
        }
    }

    #[test]
    fn cli_arguments_route_to_cli() {
        assert!(!should_launch_gui(&args(&["win-tweak-tool.exe", "--safe"])));
        assert!(!should_launch_gui(&args(&[
            "win-tweak-tool.exe",
            "--check",
            "--json"
        ])));
        assert!(!should_launch_gui(&args(&[
            "win-tweak-tool.exe",
            "--cli",
            "--plan",
            "--gaming"
        ])));
        assert!(!should_launch_gui(&args(&[
            "win-tweak-tool.exe",
            "--repair",
            "sfc"
        ])));
    }

    #[test]
    fn mixed_gui_and_cli_or_unknown_flags_route_to_cli() {
        for mixed in [
            &["win-tweak-tool.exe", "--gui", "--safe"][..],
            &["win-tweak-tool.exe", "-g", "--safe"][..],
            &["win-tweak-tool.exe", "--gui", "--check"][..],
            &["win-tweak-tool.exe", "--gui", "--restore-defaults"][..],
            &["win-tweak-tool.exe", "--gui", "--bogus"][..],
            &["win-tweak-tool.exe", "--gui", "--restore-session", "--safe"][..],
            &["win-tweak-tool.exe", "--restore-session"][..],
            &["win-tweak-tool.exe", "--restore-session", "--safe"][..],
        ] {
            let parsed = args(mixed);
            assert!(
                !should_launch_gui(&parsed),
                "mixed or non-GUI invocation {:?} must route to CLI",
                mixed
            );
            assert!(
                !should_restore_gui_session(&parsed),
                "mixed or non-GUI invocation {:?} must not restore GUI session",
                mixed
            );
        }
    }
}
