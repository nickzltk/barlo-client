#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args()
        .skip(1)
        .any(|arg| arg == "--uninstall-cleanup")
    {
        match barlo_client_lib::run_uninstall_cleanup() {
            Ok(report) => {
                println!(
                    "Removed Barlo data and {} Client Bridge Mod paths (data dir removed: {}).",
                    report.mod_paths.len(),
                    report.data_dir_removed
                );
                std::process::exit(0);
            }
            Err(error) => {
                eprintln!("Barlo cleanup failed: {error}");
                std::process::exit(1);
            }
        }
    }
    barlo_client_lib::run()
}
