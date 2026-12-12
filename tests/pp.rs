use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::{env, fs};

use badcc::preprocessor::{Lexer, PpTokenKind};
use libtest_mimic::{Arguments, Failed, Trial};

fn main() {
    let args = Arguments::from_args();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pp");

    let mut files = Vec::new();
    collect_c_files(&root, &mut files);
    files.sort();

    let oracle = env::var("DIFFTEST").ok().filter(|s| !s.is_empty());
    let bless = env::var_os("BLESS").is_some_and(|v| !v.is_empty() && v != "0");

    let tests = files
        .into_iter()
        .map(|path| {
            let name = path
                .strip_prefix(&root)
                .unwrap()
                .with_extension("")
                .display()
                .to_string();

            let ignored = oracle
                .as_deref()
                .is_some_and(|oracle| should_skip_difftest(&path, oracle));

            let oracle = oracle.clone();
            Trial::test(name, move || run_fixture(&path, oracle.as_deref(), bless))
                .with_ignored_flag(ignored)
        })
        .collect();

    libtest_mimic::run(&args, tests).exit();
}

fn collect_c_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("can't read directory").flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_c_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "c") {
            out.push(path);
        }
    }
}

fn fixture_args(c_path: &Path, dir: &Path) -> Vec<String> {
    let args_path = c_path.with_extension("args");
    if let Ok(extra) = fs::read_to_string(&args_path) {
        extra.split_whitespace().map(str::to_owned).collect()
    } else if dir.join("inc").is_dir() {
        vec!["-I".into(), "inc".into()]
    } else {
        Vec::new()
    }
}

fn should_skip_difftest(c_path: &Path, oracle: &str) -> bool {
    let Ok(content) = fs::read_to_string(c_path.with_extension("nodiff")) else {
        return false;
    };

    let oracle_name = Path::new(oracle)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(oracle);

    let mut has_entries = false;
    for line in content.lines() {
        let entry = line.split('#').next().unwrap().trim();
        if entry.is_empty() {
            continue;
        }
        has_entries = true;
        if entry == "all"
            || oracle_name == entry
            || oracle_name
                .strip_prefix(entry)
                .is_some_and(|rest| rest.starts_with('-'))
        {
            return true;
        }
    }

    !has_entries
}

fn run_fixture(c_path: &Path, oracle: Option<&str>, should_bless: bool) -> Result<(), Failed> {
    let dir = c_path.parent().unwrap();
    let file = c_path.file_name().unwrap();
    let extra_args = fixture_args(c_path, dir);

    let output = Command::new(env!("CARGO_BIN_EXE_badcc"))
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .env("COLUMNS", "100")
        .args(&extra_args)
        .arg(file)
        .output()
        .map_err(|e| format!("failed to run badcc: {e}"))?;

    if let Some(oracle) = oracle {
        return difftest(oracle, dir, file, &extra_args, &output);
    }

    let actual_out = String::from_utf8_lossy(&output.stdout);
    let actual_err = String::from_utf8_lossy(&output.stderr);

    let out_path = c_path.with_extension("out");
    let err_path = c_path.with_extension("err");

    if should_bless {
        bless(&out_path, &actual_out)?;
        bless(&err_path, &actual_err)?;
        return Ok(());
    }

    let expected_out = fs::read_to_string(&out_path).unwrap_or_default();
    let expected_err = fs::read_to_string(&err_path).unwrap_or_default();
    let expect_fail = expected_err.contains(": error: ");

    if output.status.success() == expect_fail {
        return Err(format!(
            "unexpected exit status: {}\n--- stderr ---\n{actual_err}",
            output.status
        )
        .into());
    }
    if actual_out != expected_out {
        return Err(format!(
            "stdout mismatch\n--- expected ---\n{expected_out}--- actual ---\n{actual_out}"
        )
        .into());
    }
    if actual_err != expected_err {
        return Err(format!(
            "stderr mismatch\n--- expected ---\n{expected_err}--- actual ---\n{actual_err}"
        )
        .into());
    }

    Ok(())
}

fn difftest(
    oracle: &str,
    dir: &Path,
    file: &OsStr,
    extra_args: &[String],
    badcc_out: &Output,
) -> Result<(), Failed> {
    let oracle_out = Command::new(oracle)
        .current_dir(dir)
        .args(["-E", "-P", "-std=c23", "-trigraphs", "-undef"])
        .args(extra_args)
        .arg(file)
        .output()
        .map_err(|e| format!("failed to run `{oracle}`: {e}"))?;

    if badcc_out.status.success() != oracle_out.status.success() {
        return Err(format!(
            "exit status mismatch: badcc={}, {oracle}={}\n--- badcc stderr ---\n{}\n--- {oracle} stderr ---\n{}",
            badcc_out.status,
            oracle_out.status,
            String::from_utf8_lossy(&badcc_out.stderr),
            String::from_utf8_lossy(&oracle_out.stderr),
        )
        .into());
    }

    if !badcc_out.status.success() {
        return Ok(());
    }

    let got = lex_kinds("<badcc>", &badcc_out.stdout);
    let exp = lex_kinds(oracle, &oracle_out.stdout);

    if got != exp {
        let idx = got
            .iter()
            .zip(&exp)
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| got.len().min(exp.len()));
        let start = idx.saturating_sub(3);
        return Err(format!(
            "token mismatch at index {idx} (badcc len={}, {oracle} len={})\n  badcc:  {:?}\n  {oracle}: {:?}",
            got.len(),
            exp.len(),
            &got[start..(idx + 4).min(got.len())],
            &exp[start..(idx + 4).min(exp.len())],
        )
        .into());
    }

    Ok(())
}

fn lex_kinds(name: &str, bytes: &[u8]) -> Vec<PpTokenKind> {
    let mut lexer = Lexer::from_bytes(name, bytes.to_vec());
    let mut kinds = Vec::new();
    while let Some(tok) = lexer.next_token() {
        kinds.push(tok.kind);
    }
    kinds
}

fn bless(path: &Path, content: &str) -> Result<(), Failed> {
    if content.is_empty() {
        let _ = fs::remove_file(path);
    } else {
        fs::write(path, content).map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    }
    Ok(())
}
