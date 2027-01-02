use std::path::{Path, PathBuf};
use std::process::ExitCode;

use zilck::files::DiskFiles;
use zilck::mdl::Interp;

/// The stack the evaluator runs on. ZIL source recurses as deeply as its
/// author liked, and the main thread's stack is too small to count on.
const STACK_SIZE: usize = 64 * 1024 * 1024;

/// How much of that stack evaluation may use before it gives up with an
/// error. The rest is headroom for whatever is running when it does.
const STACK_BUDGET: usize = 48 * 1024 * 1024;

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
        Some("eval") => match (args.next(), args.next()) {
            (Some(file), None) => eval(PathBuf::from(file)),
            _ => {
                eprintln!("zilck: eval takes exactly one file.");
                ExitCode::FAILURE
            }
        },
        Some(other) => {
            eprintln!("zilck: I don't know what to do with '{other}' yet.");
            eprintln!();
            print_usage();
            ExitCode::FAILURE
        }
    }
}

/// Evaluates a file on a thread with room to recurse.
fn eval(path: PathBuf) -> ExitCode {
    let worker = std::thread::Builder::new()
        .name("eval".to_owned())
        .stack_size(STACK_SIZE)
        .spawn(move || eval_file(&path));

    match worker.map(std::thread::JoinHandle::join) {
        Ok(Ok(code)) => code,
        Ok(Err(_)) => {
            eprintln!("zilck: the evaluator crashed. That's a bug in zilck, not in your source.");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("zilck: couldn't start the evaluator: {error}");
            ExitCode::FAILURE
        }
    }
}

fn eval_file(path: &Path) -> ExitCode {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        eprintln!("zilck: '{}' isn't a file name.", path.display());
        return ExitCode::FAILURE;
    };
    // Files that the source inserts are looked for next to it.
    let root = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };

    let mut interp = Interp::with_files(DiskFiles::new(root));
    interp.set_stack_budget(STACK_BUDGET);

    if let Err(error) = interp.load(name) {
        eprintln!("zilck: {error}");
        return ExitCode::FAILURE;
    }

    let errors = interp.errors();
    for error in errors {
        eprintln!("{}", interp.describe(error));
    }
    match errors.len() {
        0 => ExitCode::SUCCESS,
        1 => {
            eprintln!("1 error");
            ExitCode::FAILURE
        }
        count => {
            eprintln!("{count} errors");
            ExitCode::FAILURE
        }
    }
}

fn print_usage() {
    println!("zilck {}", zilck::VERSION);
    println!("The ZIL Compilation Kit");
    println!();
    println!("Usage: zilck [OPTIONS] [COMMAND]");
    println!();
    println!("Commands:");
    println!("  eval <FILE>    Evaluate a file and print whatever it prints");
    println!();
    println!("Options:");
    println!("  -h, --help     Print this help");
    println!("  -V, --version  Print the version");
    println!();
    println!("Nothing compiles yet. That part is coming.");
}
