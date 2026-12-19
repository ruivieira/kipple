//! Execute a snippet: the file itself, with the built arguments.

use std::fs;
use std::path::Path;
use std::process::Command;

/// Run the snippet at `path` with `args`, inheriting stdio, and return its
/// exit code (or `128 + signal` when killed by a signal).
///
/// Files with a shebang are executed directly (they must be executable); a
/// `.sh`/`.bash` file without one runs under `sh`. Anything else without a
/// shebang is an error.
pub fn execute(path: &Path, args: &[String]) -> Result<i32, String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut cmd = if bytes.starts_with(b"#!") {
        Command::new(path)
    } else {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        match ext {
            "" | "sh" | "bash" => {
                let mut c = Command::new("sh");
                c.arg(path);
                c
            }
            _ => {
                return Err(format!(
                    "snippet `{}` has no shebang — add `#!/usr/bin/env ...` as its first line",
                    path.file_name().unwrap_or_default().to_string_lossy()
                ));
            }
        }
    };
    cmd.args(args);

    let status = cmd.status().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!(
            "failed to run {}: {e} — is the shebang interpreter installed?",
            path.display()
        ),
        std::io::ErrorKind::PermissionDenied => format!(
            "{} is not executable — run `chmod +x {}`",
            path.display(),
            path.display()
        ),
        _ => format!("failed to run {}: {e}", path.display()),
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return Ok(128 + sig);
        }
    }
    Ok(status.code().unwrap_or(1))
}
