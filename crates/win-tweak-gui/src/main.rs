fn main() -> eframe::Result<()> {
    let restore_session = std::env::args().any(|a| a == "--restore-session");
    win_tweak_gui::run_gui(restore_session)
}
