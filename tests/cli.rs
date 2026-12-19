//! End-to-end tests driving the compiled binary.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_kipple")
}

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("kipple-test-{tag}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Write an executable snippet — kipple runs the file itself, so it needs +x.
#[cfg(unix)]
fn write_snippet(dir: &PathBuf, name: &str, content: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    fs::write(&path, content).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(not(unix))]
fn write_snippet(dir: &PathBuf, name: &str, content: &str) {
    fs::write(dir.join(name), content).unwrap();
}

fn kipple(dir: &PathBuf, args: &[&str]) -> Output {
    Command::new(bin())
        .arg("--dir")
        .arg(dir)
        .args(args)
        .output()
        .unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn init_list_show_run_roundtrip() {
    let dir = temp_dir("round");

    // init creates the examples
    let out = kipple(&dir, &["init"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(dir.join("greet.sh").exists());
    assert!(dir.join("serve.py").exists());

    // a second init keeps existing files
    let out = kipple(&dir, &["init"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("kept"), "{}", stdout(&out));

    // every shipped example parses cleanly
    let out = kipple(&dir, &["list"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).is_empty(), "parse errors: {}", stderr(&out));
    let list = stdout(&out);
    for name in ["greet", "serve", "palindrome", "base64"] {
        assert!(list.contains(name), "missing {name} in:\n{list}");
    }

    // show prints the command line: positional value + flags with defaults
    let out = kipple(&dir, &["show", "greet", "-p", "name=Ada"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let expected = format!(
        "{} Ada --greeting Hello --lang en\n",
        dir.join("greet.sh").display()
    );
    assert_eq!(stdout(&out), expected);

    // a chosen option lands on the command line
    let out = kipple(&dir, &["show", "greet", "-p", "name=Ada", "-p", "lang=fr"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("--lang fr"), "{}", stdout(&out));

    // run executes the example for real, passing the arguments
    let out = kipple(&dir, &["run", "greet", "-p", "name=Ada"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "Hello, Ada!\n");

    // run executes the snippet and propagates its exit code
    write_snippet(
        &dir,
        "boom.sh",
        "#!/bin/sh\n# @param name - n\necho \"hi $1\"\nexit 3\n",
    );
    let out = kipple(&dir, &["run", "boom", "-p", "name=Ada"]);
    assert_eq!(out.status.code(), Some(3), "{}", stderr(&out));
    assert_eq!(stdout(&out), "hi Ada\n");

    // run --print shows the command without executing
    let out = kipple(&dir, &["run", "boom", "-p", "name=Ada", "--print"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let expected = format!("{} Ada\n", dir.join("boom.sh").display());
    assert_eq!(stdout(&out), expected);
}

#[test]
fn flag_params_pass_cli_args() {
    let dir = temp_dir("flags");
    write_snippet(
        &dir,
        "flag.sh",
        "#!/bin/sh\n# @param target - t\n# @--force - f\necho \"target=$1 flag=$2\"\n",
    );

    // `-p` keys drop the leading dashes of the flag name
    let out = kipple(&dir, &["run", "flag", "-p", "target=x", "-p", "force=true"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "target=x flag=--force\n");

    // unchecked checkbox adds nothing
    let out = kipple(
        &dir,
        &["run", "flag", "-p", "target=x", "-p", "force=false"],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "target=x flag=\n");

    // the default for a checkbox is unchecked
    let out = kipple(&dir, &["run", "flag", "-p", "target=x"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "target=x flag=\n");
}

#[test]
fn missing_params_fail_without_tty() {
    let dir = temp_dir("missing");
    write_snippet(
        &dir,
        "greet.sh",
        "#!/bin/sh\n# @param name - n\necho \"$1\"\n",
    );
    let out = kipple(&dir, &["run", "greet"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("missing required parameters"), "{err}");
    assert!(err.contains("name"), "{err}");
}

#[test]
fn unknown_param_is_rejected() {
    let dir = temp_dir("unknown");
    write_snippet(
        &dir,
        "greet.sh",
        "#!/bin/sh\n# @param name - n\necho \"$1\"\n",
    );
    let out = kipple(&dir, &["show", "greet", "-p", "name=A", "-p", "bogus=1"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("no parameter `bogus`"), "{err}");
}

#[test]
fn invalid_typed_value_is_rejected() {
    let dir = temp_dir("typed");
    write_snippet(
        &dir,
        "port.sh",
        "#!/bin/sh\n# @param port:int - port\necho \"$1\"\n",
    );
    let out = kipple(&dir, &["show", "port", "-p", "port=abc"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("must be an integer"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn show_keeps_placeholders_and_warns() {
    let dir = temp_dir("warn");
    write_snippet(
        &dir,
        "x.sh",
        "#!/bin/sh\n# @param name - n\necho {{name}} {{typo}}\n",
    );
    let out = kipple(&dir, &["show", "x", "-p", "name=Ada"]);
    assert!(out.status.success(), "{}", stderr(&out));
    // nothing is substituted: the argument appears on the command line
    let cmd = stdout(&out);
    assert!(cmd.contains("x.sh Ada"), "{cmd}");
    let err = stderr(&out);
    assert!(err.contains("{{name}}"), "{err}");
    assert!(err.contains("{{typo}}"), "{err}");
}

#[test]
fn list_reports_broken_snippets_without_hiding_good_ones() {
    let dir = temp_dir("broken");
    write_snippet(&dir, "bad.sh", "#!/bin/sh\n# @paramm x - typo\n");
    write_snippet(&dir, "good.sh", "#!/bin/sh\necho ok\n");
    let out = kipple(&dir, &["list"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let err = stderr(&out);
    // errors are reported as `stem:line: message`
    assert!(err.contains("bad:2:"), "{err}");
    assert!(err.contains("invalid name"), "{err}");
    let list = stdout(&out);
    assert!(list.contains("good"), "{list}");
    assert!(!list.contains("bad"), "{list}");
}

#[test]
fn unknown_snippet_name_suggests_alternatives() {
    let dir = temp_dir("suggest");
    write_snippet(&dir, "greet.sh", "#!/bin/sh\necho hi\n");
    let out = kipple(&dir, &["show", "gret"]);
    assert!(!out.status.success());
    let err = stderr(&out);
    assert!(err.contains("did you mean"), "{err}");
    assert!(err.contains("greet"), "{err}");
}

#[test]
fn missing_directory_tells_user_to_init() {
    let dir = PathBuf::from("/nonexistent/kipple-dir-for-test");
    let out = kipple(&dir, &["list"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("kipple init"), "{}", stderr(&out));
}
