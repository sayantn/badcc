use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use libtest_mimic::{Arguments, Failed, Trial};

fn main() {
    let args = Arguments::from_args();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pp");
    let mut files = Vec::new();
    collect_c_files(&root, &mut files);
    files.sort();

    let tests = files
        .into_iter()
        .map(|path| {
            let name = path
                .strip_prefix(&root)
                .unwrap()
                .with_extension("")
                .display()
                .to_string();
            Trial::test(name, move || run_fixture(&path))
        })
        .collect();

    libtest_mimic::run(&args, tests).exit();
}

fn collect_c_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_c_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "c") {
            out.push(path);
        }
    }
}

fn run_fixture(c_path: &Path) -> Result<(), Failed> {
    let dir = c_path.parent().unwrap();
    let file = c_path.file_name().unwrap();

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_badcc"));
    cmd.current_dir(dir)
        .env("NO_COLOR", "1")
        .env("COLUMNS", "100")
        .arg(file);

    let args_path = c_path.with_extension("args");
    if let Ok(extra) = fs::read_to_string(&args_path) {
        cmd.args(extra.split_whitespace());
    } else if dir.join("inc").is_dir() {
        cmd.args(["-I", "inc"]);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("failed to run badcc: {e}"))?;
    let actual_out = String::from_utf8_lossy(&output.stdout);
    let actual_err = String::from_utf8_lossy(&output.stderr);

    let out_path = c_path.with_extension("out");
    let err_path = c_path.with_extension("err");

    if env::var_os("BLESS").is_some() {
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

fn bless(path: &Path, contents: &str) -> Result<(), Failed> {
    if contents.is_empty() {
        let _ = fs::remove_file(path);
    } else {
        fs::write(path, contents)
            .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    }
    Ok(())
}
