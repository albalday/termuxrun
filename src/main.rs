mod env;
mod install;
mod jobs;
mod mcp;

use std::io;
use std::process::ExitCode;

fn run(args: &[String]) -> io::Result<u8> {
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["--version" | "-V"] => println!("termuxrun {}", env!("CARGO_PKG_VERSION")),
        [] | ["--help" | "-h"] => println!(
            "termuxrun mcp
termuxrun install [--target agy|json] [--bashrc] [--force]
termuxrun uninstall [--target agy]
termuxrun doctor
termuxrun exec [--cwd DIR] -- COMMAND [ARG...]
termuxrun --version | --help"
        ),
        ["mcp"] => mcp::serve()?,
        ["doctor"] => install::doctor()?,
        ["install", opts @ ..] => install::install(opts)?,
        ["uninstall"] | ["uninstall", "--target", "agy"] => install::uninstall()?,
        ["exec", "--", cmd @ ..] => return env::exec(".", cmd),
        ["exec", "--cwd", cwd, "--", cmd @ ..] => return env::exec(cwd, cmd),
        _ => {
            eprintln!("Consulta termuxrun --help");
            return Ok(2);
        }
    }
    Ok(0)
}

fn main() -> ExitCode {
    match run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("termuxrun: {e}");
            ExitCode::FAILURE
        }
    }
}
