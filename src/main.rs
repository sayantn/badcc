use std::fs;
use std::io::{self, Write as _};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use badcc::{Lexer, Preprocessor, Whitespace, TargetOptions};

#[derive(Debug, Parser)]
#[command(name = "badcc", about = "A Bad C compiler")]
struct Cli {
    /// Input C source file
    file: PathBuf,

    /// Write output to FILE instead of stdout
    #[arg(short = 'o', long = "output", value_name = "FILE")]
    output: Option<PathBuf>,

    /// Add directory to `#include` search path
    #[arg(short = 'I', long = "include", value_name = "DIR")]
    include_dirs: Vec<PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let lexer = match Lexer::open(&cli.file) {
        Ok(lexer) => lexer,
        Err(err) => {
            eprintln!("error: failed to read `{}`: {err}", cli.file.display());
            return ExitCode::FAILURE;
        }
    };

    let text = preprocess_to_vec(lexer, &cli.include_dirs);
    badcc::finish();

    let write_res = match &cli.output {
        Some(path) => fs::write(path, &text),
        None => {
            let mut stdout = io::stdout().lock();
            stdout.write_all(&text).and_then(|()| stdout.flush())
        }
    };
    if let Err(err) = write_res {
        eprintln!("error: failed to write output: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

fn preprocess_to_vec(lexer: Lexer, include_dirs: &[PathBuf]) -> Vec<u8> {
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
