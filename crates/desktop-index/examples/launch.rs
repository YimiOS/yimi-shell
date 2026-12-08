//! Minimal catalog launcher for diagnosing the same path used by Dock/Search.
fn main() -> std::process::ExitCode {
    let Some(id) = std::env::args().nth(1) else {
        eprintln!("usage: launch <desktop:ID|mapp:ID|iapp:ID>");
        return std::process::ExitCode::FAILURE;
    };
    match yimi_desktop_index::launch(&id) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
