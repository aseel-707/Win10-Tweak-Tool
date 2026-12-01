use std::env;
use std::process;

/// Decides whether the unified executable should launch the GUI or dispatch to the CLI.
///
/// - Help/version flags (`--help`, `-h`, `--version`, `-V`) always route to the CLI,
///   even if `--gui`/`-g` is also provided.
/// - Empty arguments (or only `argv[0]`) launch the GUI.
/// - Explicit `--gui` or `-g` launches the GUI.
/// - All other arguments route to the CLI.
pub(crate) fn should_launch_gui(args: &[String]) -> bool {
    let is_help_or_version = args
        .iter()
        .any(|a| matches!(a.as_str(), "--help" | "-h" | "--version" | "-V"));

    !is_help_or_version && (args.len() <= 1 || args.iter().any(|a| a == "--gui" || a == "-g"))
}

fn main() {
    let args: Vec<String> = env::args().collect();

    if should_launch_gui(&args) {
        if let Err(e) = win_tweak_gui::run_gui() {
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
    use super::should_launch_gui;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn empty_or_binary_only_launches_gui() {
        assert!(should_launch_gui(&[]));
        assert!(should_launch_gui(&args(&["win-tweak-tool.exe"])));
    }

    #[test]
    fn explicit_gui_flags_launch_gui() {
        assert!(should_launch_gui(&args(&["win-tweak-tool.exe", "--gui"])));
        assert!(should_launch_gui(&args(&["win-tweak-tool.exe", "-g"])));
    }

    #[test]
    fn help_and_version_override_gui_flags() {
        for flag in ["--help", "-h", "--version", "-V"] {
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
}
