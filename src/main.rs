use std::fs;
use std::io::{self, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;

use badcc::{
    TargetOptions,
    preprocessor::{Lexer, Preprocessor, Whitespace},
};
use clap::{Arg, ArgAction, Command, value_parser};

fn main() -> ExitCode {
    env_logger::init();

    let matches = Command::new("badcc")
        .arg(
            Arg::new("input")
                .required(true)
                .value_parser(value_parser!(PathBuf)),
        )
        .arg(
            Arg::new("output")
                .short('o')
                .long("output")
                .value_parser(value_parser!(PathBuf)),
        )
        .arg(
            Arg::new("include")
                .short('I')
                .long("include")
                .action(ArgAction::Append)
                .value_parser(value_parser!(PathBuf)),
        )
        .get_matches();

    let input: &PathBuf = matches.get_one("input").unwrap();
    let output: Option<&PathBuf> = matches.get_one("output");
    let include_dirs: Vec<PathBuf> = matches
        .get_many("include")
        .unwrap_or_default()
        .cloned()
        .collect();

    let lexer = match Lexer::open(input) {
        Ok(lexer) => lexer,
        Err(err) => {
            eprintln!("error: failed to read `{}`: {err}", input.display());
            return ExitCode::FAILURE;
        }
    };

    let bytes = preprocess_to_vec(lexer, include_dirs);
    badcc::abort_if_errors();

    let write_res = if let Some(path) = output {
        fs::write(path, &bytes)
    } else {
        let mut stdout = io::stdout().lock();
        stdout.write_all(&bytes).and_then(|()| stdout.flush())
    };

    badcc::finish();

    if let Err(err) = write_res {
        eprintln!("error: failed to write output: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

fn preprocess_to_vec(lexer: Lexer, include_dirs: Vec<PathBuf>) -> Vec<u8> {
    let mut pp = Preprocessor::new(lexer, include_dirs, TargetOptions::X86_64_LINUX);
    let mut out = Vec::new();
    let mut chunk = Vec::new();
    let mut first = true;

    while pp.next_chunk(&mut chunk) {
        for tok in chunk.drain(..) {
            if !first {
                match tok.whitespace {
                    Whitespace::None => {}
                    Whitespace::Space => out.push(b' '),
                    Whitespace::Newline => out.push(b'\n'),
                }
            }
            first = false;
            tok.kind.write_bytes(&mut out);
        }
    }

    if !out.is_empty() {
        out.push(b'\n');
    }
    out
}
