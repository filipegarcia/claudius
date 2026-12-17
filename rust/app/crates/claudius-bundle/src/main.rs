use std::process::ExitCode;

fn main() -> ExitCode {
    match claudius_bundle::cli::run(std::env::args_os()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("claudius-bundle: {err:#}");
            ExitCode::FAILURE
        }
    }
}
