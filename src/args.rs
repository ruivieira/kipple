//! Building the snippet's command line from parameter values.
//!
//! Parameters are passed as CLI arguments, not substituted into the body:
//! dashed names become flags (`--port 8000`), bare names contribute
//! positionally (a text value contributes just its value, a checked checkbox
//! contributes its name).

use std::collections::HashSet;
use std::path::Path;

use crate::snippet::{Param, ParamKind, is_true};

/// Build the argument vector (without the program name) for a snippet.
pub fn build_args(params: &[Param], values: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for (p, v) in params.iter().zip(values) {
        if p.kind == ParamKind::Bool {
            if is_true(v) {
                out.push(p.name.clone());
            }
            continue;
        }
        if v.trim().is_empty() {
            continue; // optional and left empty
        }
        if p.name.starts_with('-') {
            out.push(p.name.clone());
            out.push(v.clone());
        } else {
            out.push(v.clone());
        }
    }
    out
}

/// A shell-quoted command line: `<path> <args…>`.
pub fn display_command(path: &Path, args: &[String]) -> String {
    let mut parts = vec![shell_quote(&path.display().to_string())];
    parts.extend(args.iter().map(|a| shell_quote(a)));
    parts.join(" ")
}

fn shell_quote(s: &str) -> String {
    let safe = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=+,@%".contains(c));
    if safe {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Warn about `{{name}}` left in the body — nothing substitutes it anymore.
pub fn leftover_placeholders(body: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(rel) = body[i + 2..].find("}}") {
                let inner = body[i + 2..i + 2 + rel].trim();
                if !inner.is_empty()
                    && inner
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    && seen.insert(inner.to_string())
                {
                    out.push(format!(
                        "`{{{{{inner}}}}}` in the body is not substituted — parameters are passed as CLI arguments"
                    ));
                }
                i = i + 2 + rel + 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snippet::parse_str;
    use std::path::Path;

    fn params_of(decls: &[&str]) -> Vec<Param> {
        let src = decls.join("\n") + "\necho\n";
        parse_str("t", Path::new("t.sh"), &src).unwrap().params
    }

    #[test]
    fn builds_positional_and_flag_args() {
        let params = params_of(&[
            "# @param name - n",
            "# @--greeting = Hi - g",
            "# @--lang ? en | fr - l",
            "# @foo - f",
            "# @--json - j",
        ]);
        let values = vec![
            "Ada".to_string(),
            "Hello".to_string(),
            "fr".to_string(),
            "false".to_string(),
            "true".to_string(),
        ];
        assert_eq!(
            build_args(&params, &values),
            vec!["Ada", "--greeting", "Hello", "--lang", "fr", "--json"]
        );
    }

    #[test]
    fn skips_empty_optional_values() {
        let params = params_of(&["# @param note? - n", "# @param name - x"]);
        let values = vec!["".to_string(), "hi".to_string()];
        assert_eq!(build_args(&params, &values), vec!["hi"]);
    }

    #[test]
    fn quotes_display_command() {
        let cmd = display_command(
            Path::new("/tmp/my snippet.sh"),
            &["a b".to_string(), "ok".to_string()],
        );
        assert_eq!(cmd, "'/tmp/my snippet.sh' 'a b' ok");
    }

    #[test]
    fn warns_about_leftover_placeholders() {
        let w = leftover_placeholders("echo {{name}} {{ }} {{name}}");
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("{{name}}"), "{}", w[0]);
        assert!(leftover_placeholders("echo hi").is_empty());
    }
}
