use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);

    match args.next().as_deref() {
        Some("--version" | "-V") => {
            println!("zilck {}", zilck::VERSION);
            ExitCode::SUCCESS
        }
        Some("--help" | "-h") | None => {
            print_usage();
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("zilck: I don't know what to do with '{other}' yet.");
            eprintln!();
            print_usage();
            ExitCode::FAILURE
        }
    }
}

fn print_usage() {
    println!("zilck {}", zilck::VERSION);
    println!("The ZIL Compilation Kit");
    println!();
    println!("Usage: zilck [OPTIONS]");
    println!();
    println!("Options:");
    println!("  -h, --help     Print this help");
    println!("  -V, --version  Print the version");
    println!();
    println!("Nothing compiles yet. That part is coming.");
}
