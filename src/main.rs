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
            "termuxrun - Local MCP server for running shell commands in Android Termux

Usage:
  termuxrun mcp                                      Run the MCP stdio server
  termuxrun install [--target agy|json] [--bashrc] [--force]
                                                     Install the Antigravity CLI plugin or print JSON config
  termuxrun uninstall [--target agy]                 Remove the Antigravity CLI plugin
  termuxrun doctor                                   Check Termux shell, linker, and plugin setup
  termuxrun exec [--cwd DIR] -- COMMAND [ARG...]     Run a command directly using the Termux environment
  termuxrun --version | --help                       Print version or this help message"
        ),
        ["mcp"] => mcp::serve()?,
        ["doctor"] => install::doctor()?,
        ["install", opts @ ..] => install::install(opts)?,
        ["uninstall"] | ["uninstall", "--target", "agy"] => install::uninstall()?,
        ["exec", "--", cmd @ ..] => return env::exec(".", cmd),
        ["exec", "--cwd", cwd, "--", cmd @ ..] => return env::exec(cwd, cmd),
        _ => {
            eprintln!("Unknown arguments. Run `termuxrun --help` for usage.");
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
