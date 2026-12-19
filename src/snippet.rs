//! Snippet files: discovery and the comment-directive format.
//!
//! A snippet is an executable file. Its comments declare parameters that are
//! passed to the snippet as command-line arguments when it runs:
//!
//! ```text
//! #!/usr/bin/env bash
//! # @description Greet someone
//! # @param name - Who to greet        → snippet Ada
//! # @--greeting = Hello - Greeting    → snippet Ada --greeting Hello
//! # @--lang ? en | fr | es - Language → snippet Ada --lang fr
//! # @--verbose - Verbose mode         → snippet Ada --verbose (when checked)
//! ```
//!
//! Two directive styles:
//! - `@param name …` — a value field (text, or a select when it has `?choices`)
//! - `@name …` (bare) — a flag: a true/false checkbox unless it has
//!   `?choices` (select) or `= default` (text field with that default)
//!
//! Argument shape: names written with `-`/`--` become flags
//! (`--port 8000`); bare names pass positionally (a text value contributes
//! just its value, a checked checkbox contributes its name).

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    Str,
    Int,
    Float,
    Bool,
}

/// Which directive style produced a parameter — it picks the default widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParamStyle {
    /// `@param name …`
    Value,
    /// bare `@name …`
    Flag,
}

/// Form widget for a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Widget {
    Text,
    Select,
    Checkbox,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub kind: ParamKind,
    pub description: String,
    pub default: Option<String>,
    pub choices: Vec<String>,
    /// Required unless it has a default or was marked optional with `?`.
    /// Never true for checkboxes (unchecked is a valid state).
    pub required: bool,
}

impl Param {
    pub fn widget(&self) -> Widget {
        if !self.choices.is_empty() {
            Widget::Select
        } else if self.kind == ParamKind::Bool {
            Widget::Checkbox
        } else {
            Widget::Text
        }
    }
}

#[derive(Debug, Clone)]
pub struct Snippet {
    pub name: String,
    pub path: PathBuf,
    pub description: String,
    pub params: Vec<Param>,
    pub body: String,
}

/// Truthy for a checkbox value.
pub fn is_true(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "yes")
}

/// Words accepted as a boolean value.
fn is_bool_word(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "true" | "false" | "yes" | "no"
    )
}

impl Snippet {
    /// Check every value against its parameter definition.
    pub fn validate(&self, values: &[String]) -> Result<(), String> {
        debug_assert_eq!(
            self.params.len(),
            values.len(),
            "one value per parameter is required"
        );
        for (p, v) in self.params.iter().zip(values) {
            let trimmed = v.trim();
            if p.required && trimmed.is_empty() {
                return Err(format!("`{}` is required", p.name));
            }
            if trimmed.is_empty() {
                continue; // optional and left empty
            }
            match p.kind {
                ParamKind::Int => {
                    trimmed
                        .parse::<i64>()
                        .map_err(|_| format!("`{}` must be an integer, got `{v}`", p.name))?;
                }
                ParamKind::Float => {
                    trimmed
                        .parse::<f64>()
                        .map_err(|_| format!("`{}` must be a number, got `{v}`", p.name))?;
                }
                ParamKind::Bool => {
                    if !is_bool_word(trimmed) {
                        return Err(format!("`{}` must be true or false, got `{v}`", p.name));
                    }
                }
                ParamKind::Str => {}
            }
            if !p.choices.is_empty() && !p.choices.iter().any(|c| c.as_str() == trimmed) {
                return Err(format!(
                    "`{}` must be one of: {}",
                    p.name,
                    p.choices.join(", ")
                ));
            }
        }
        Ok(())
    }
}

/// Load every snippet in `dir`. Snippets that fail to parse are skipped and
/// reported in the second element.
pub fn load(dir: &Path) -> (Vec<Snippet>, Vec<String>) {
    let mut snippets = Vec::new();
    let mut errors = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            errors.push(format!("{}: {e}", dir.display()));
            return (snippets, errors);
        }
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && !p
                    .file_name()
                    .map_or(false, |n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    paths.sort();
    for path in paths {
        match parse(&path) {
            Ok(s) => snippets.push(s),
            Err(e) => errors.push(e),
        }
    }
    (snippets, errors)
}

pub fn parse(path: &Path) -> Result<Snippet, String> {
    let body = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("snippet")
        .to_string();
    parse_str(&name, path, &body)
}

/// Parse snippet source. Errors read `name:line: message`.
pub fn parse_str(name: &str, path: &Path, body: &str) -> Result<Snippet, String> {
    let mut snippet = Snippet {
        name: name.to_string(),
        path: path.to_path_buf(),
        description: String::new(),
        params: Vec::new(),
        body: body.to_string(),
    };

    for (i, line) in body.lines().enumerate() {
        let lineno = i + 1;
        let Some(content) = comment_content(line) else {
            continue;
        };
        let content = content.trim();
        let Some(directive) = content.strip_prefix('@') else {
            continue;
        };
        let (dname, drest) = match directive.find(char::is_whitespace) {
            Some(pos) => (&directive[..pos], directive[pos..].trim()),
            None => (directive, ""),
        };

        let p = match dname {
            "description" => {
                if drest.is_empty() {
                    return Err(format!("{name}:{lineno}: @description needs text"));
                }
                snippet.description = drest.to_string();
                None
            }
            "param" => {
                if drest.is_empty() {
                    return Err(format!("{name}:{lineno}: @param needs a name"));
                }
                Some(
                    parse_param(drest, ParamStyle::Value)
                        .map_err(|m| format!("{name}:{lineno}: {m}"))?,
                )
            }
            // Anything else is a bare flag declaration: `@foo`, `@-v`,
            // `@--bar`, `@--baz ? a | b`.
            _ => Some(
                parse_param(directive, ParamStyle::Flag)
                    .map_err(|m| format!("{name}:{lineno}: {m}"))?,
            ),
        };

        if let Some(p) = p {
            let key = p.name.trim_start_matches('-');
            if snippet
                .params
                .iter()
                .any(|e| e.name.trim_start_matches('-') == key)
            {
                return Err(format!("{name}:{lineno}: duplicate parameter `{}`", p.name));
            }
            snippet.params.push(p);
        }
    }

    if snippet.description.is_empty() {
        snippet.description = body
            .lines()
            .map(str::trim)
            .find(|l| {
                !l.is_empty() && !l.starts_with("#!") && !l.starts_with('#') && !l.starts_with("//")
            })
            .map(|l| truncate(l, 70))
            .unwrap_or_default();
    }
    Ok(snippet)
}

/// Content of a full-line comment (`#` or `//`), if the line is one.
fn comment_content(line: &str) -> Option<&str> {
    let t = line.trim_start();
    t.strip_prefix('#').or_else(|| t.strip_prefix("//"))
}

fn parse_param(spec: &str, style: ParamStyle) -> Result<Param, String> {
    let spec = spec.trim();

    // description: everything after the first " - "
    let (head, description) = match spec.find(" - ") {
        Some(pos) => (&spec[..pos], spec[pos + 3..].trim()),
        None => (spec, ""),
    };
    let head = head.trim();

    // choices: " ? a | b | c" (runs to the end of the head)
    let mut name_field = head;
    let mut choices: Vec<String> = Vec::new();
    let mut default: Option<String> = None;

    if let Some(pos) = head.find(" ? ") {
        name_field = head[..pos].trim();
        choices = head[pos + 3..]
            .split('|')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if choices.is_empty() {
            return Err("`?` needs at least one choice".into());
        }
    }

    // default: " = value" inside what is left of the name field
    if let Some(pos) = name_field.find(" = ") {
        default = Some(name_field[pos + 3..].trim().to_string());
        name_field = name_field[..pos].trim();
    }

    // name[:type][?]; when there was no " - ", the first word is the name and
    // the rest becomes the description: `@param note A helpful note`
    let mut description = description.to_string();
    let mut name_type = name_field.to_string();
    if description.is_empty() {
        if let Some((first, rest)) = name_field.split_once(char::is_whitespace) {
            if split_name_type(first).is_ok() {
                name_type = first.to_string();
                description = rest.trim().to_string();
            }
        }
    }
    let (name, explicit_kind, optional) =
        split_name_type(&name_type).map_err(|e| format!("param `{name_type}`: {e}"))?;

    if !choices.is_empty() {
        if let Some(d) = &default {
            if !choices.iter().any(|c| c == d) {
                return Err(format!(
                    "default `{d}` is not one of the choices ({})",
                    choices.join(", ")
                ));
            }
        } else {
            default = Some(choices[0].clone());
        }
    }

    // Default kind: `@param` gives a text field; a bare directive is a
    // checkbox — unless it has choices (select) or a non-boolean default
    // (text field with that default).
    let kind = match style {
        ParamStyle::Value => explicit_kind.unwrap_or(ParamKind::Str),
        ParamStyle::Flag => explicit_kind.unwrap_or_else(|| {
            if !choices.is_empty() {
                ParamKind::Str
            } else if default.as_deref().is_some_and(is_bool_word) {
                ParamKind::Bool
            } else if default.is_some() {
                ParamKind::Str
            } else {
                ParamKind::Bool
            }
        }),
    };

    // Checkboxes always carry a concrete default so they are never "missing".
    let default = if kind == ParamKind::Bool {
        Some(if default.as_deref().is_some_and(is_true) {
            "true".to_string()
        } else {
            "false".to_string()
        })
    } else {
        default
    };

    // Environment variables in a default (`$PWD`, `${HOME}`) resolve when the
    // snippet is read, so the form shows the real value instead of a token
    // the script would have to expand itself.
    let default = default.map(|d| expand_env(&d, |name| std::env::var(name).ok()));

    let required = kind != ParamKind::Bool && !optional && default.is_none();
    Ok(Param {
        name,
        kind,
        description,
        default,
        choices,
        required,
    })
}

/// Replace `$NAME` and `${NAME}` in `text` with `lookup(NAME)`. References to
/// unset variables, and `$` that does not start a valid name, stay literal.
fn expand_env(text: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let valid_name = |name: &str| {
        let mut chars = name.chars();
        matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('$') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let (name, consumed) = if let Some(braced) = after.strip_prefix('{') {
            match braced.find('}') {
                Some(end) => (&braced[..end], 2 + end + 1),
                None => {
                    out.push('$');
                    rest = after;
                    continue;
                }
            }
        } else {
            let end = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            (&after[..end], 1 + end)
        };
        if valid_name(name) {
            match lookup(name) {
                Some(value) => out.push_str(&value),
                None => out.push_str(&rest[pos..pos + consumed]),
            }
            rest = &rest[pos + consumed..];
        } else {
            out.push('$');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// `name`, `name?`, `name:int`, `name?: float` — the `?` marks the parameter
/// optional (an empty value is accepted). Names may start with `-`/`--`
/// (flags). Returns the explicit `:type`, if any.
fn split_name_type(s: &str) -> Result<(String, Option<ParamKind>, bool), String> {
    let s = s.trim();
    let (name, kind) = match s.find(':') {
        Some(pos) => {
            let name = s[..pos].trim();
            let kind_str = s[pos + 1..].trim();
            let kind = match kind_str {
                "string" | "str" => ParamKind::Str,
                "int" | "i64" => ParamKind::Int,
                "float" | "f64" => ParamKind::Float,
                "bool" | "boolean" => ParamKind::Bool,
                other => {
                    return Err(format!(
                        "unknown type `:{other}` (use string, int, float or bool)"
                    ));
                }
            };
            (name, Some(kind))
        }
        None => (s, None),
    };
    let (name, optional) = match name.strip_suffix('?') {
        Some(n) => (n, true),
        None => (name, false),
    };
    let name = name.trim();
    if !is_valid_name(name) {
        return Err(format!(
            "invalid name `{name}` — use letters, digits, `_` and `-` (flags may start with `-`), and put the description after ` - `"
        ));
    }
    Ok((name.to_string(), kind, optional))
}

/// Parameter names: optional leading dashes, then letters, digits, `_` or `-`.
pub fn is_valid_name(name: &str) -> bool {
    let body = name.trim_start_matches('-');
    let mut it = body.chars();
    match it.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {
            it.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        }
        _ => false,
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let head: String = s.chars().take(max).collect();
        format!("{head}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(body: &str) -> Result<Snippet, String> {
        parse_str("test", Path::new("test.sh"), body)
    }

    #[test]
    fn parses_all_directive_forms() {
        let s = parse(concat!(
            "#!/usr/bin/env bash\n",
            "# @description Greet someone\n",
            "# @param name - Who to greet\n",
            "# @param greeting = Hello - Greeting word\n",
            "# @param lang ? en | fr | es - Language\n",
            "# @param count?:int - How often\n",
            "# @param note? A note (no dash needed)\n",
            "echo hi\n",
        ))
        .unwrap();

        assert_eq!(s.description, "Greet someone");
        assert_eq!(s.params.len(), 5);

        let name = &s.params[0];
        assert_eq!(name.name, "name");
        assert!(name.required);
        assert_eq!(name.kind, ParamKind::Str);

        let greeting = &s.params[1];
        assert_eq!(greeting.default.as_deref(), Some("Hello"));
        assert!(!greeting.required);

        let lang = &s.params[2];
        assert_eq!(lang.choices, vec!["en", "fr", "es"]);
        assert_eq!(lang.default.as_deref(), Some("en"));
        assert!(!lang.required);

        let count = &s.params[3];
        assert_eq!(count.kind, ParamKind::Int);
        assert!(!count.required); // marked optional with `?`

        let note = &s.params[4];
        assert_eq!(note.name, "note");
        assert_eq!(note.description, "A note (no dash needed)");
        assert!(!note.required);
    }

    #[test]
    fn expands_env_vars_in_defaults() {
        fn lookup(name: &str) -> Option<String> {
            match name {
                "PWD" => Some("/tmp/work".to_string()),
                "X" => Some("y".to_string()),
                _ => None,
            }
        }
        assert_eq!(expand_env("dir:$PWD", lookup), "dir:/tmp/work");
        assert_eq!(expand_env("${X}/${X}", lookup), "y/y");
        assert_eq!(expand_env("$MISSING/keep", lookup), "$MISSING/keep");
        assert_eq!(
            expand_env("100$ $1 ${bad-name}", lookup),
            "100$ $1 ${bad-name}"
        );
        assert_eq!(expand_env("plain", lookup), "plain");
    }

    #[test]
    fn default_resolves_from_environment() {
        let s = parse(concat!(
            "#!/usr/bin/env bash\n",
            "# @description work in a directory\n",
            "# @param --dir = $PWD - Directory\n",
            "echo hi\n",
        ))
        .unwrap();
        let dir = &s.params[0];
        let expected = std::env::var("PWD").expect("test runner sets PWD");
        assert_eq!(dir.default.as_deref(), Some(expected.as_str()));
    }

    #[test]
    fn parses_bare_flags() {
        let s = parse(concat!(
            "#!/bin/sh\n",
            "# @description do things\n",
            "# @foo - force it\n",
            "# @-v\n",
            "# @--bar\n",
            "# @--baz ? value1 | value2\n",
            "# @--force = true\n",
            "# @--port:int = 8000\n",
            "# @param name - a name\n",
            "# @param flag:bool - explicit bool\n",
            "echo\n",
        ))
        .unwrap();

        assert_eq!(s.params.len(), 8);

        let foo = &s.params[0];
        assert_eq!(foo.name, "foo");
        assert_eq!(foo.kind, ParamKind::Bool);
        assert_eq!(foo.default.as_deref(), Some("false"));
        assert!(!foo.required);
        assert_eq!(foo.description, "force it");
        assert_eq!(foo.widget(), Widget::Checkbox);

        let v = &s.params[1];
        assert_eq!(v.name, "-v");
        assert_eq!(v.kind, ParamKind::Bool);
        assert_eq!(v.default.as_deref(), Some("false"));

        let bar = &s.params[2];
        assert_eq!(bar.name, "--bar");
        assert_eq!(bar.kind, ParamKind::Bool);

        let baz = &s.params[3];
        assert_eq!(baz.kind, ParamKind::Str);
        assert_eq!(baz.choices, vec!["value1", "value2"]);
        assert_eq!(baz.default.as_deref(), Some("value1"));
        assert!(!baz.required);
        assert_eq!(baz.widget(), Widget::Select);

        let force = &s.params[4];
        assert_eq!(force.kind, ParamKind::Bool);
        assert_eq!(force.default.as_deref(), Some("true"));

        let port = &s.params[5];
        assert_eq!(port.kind, ParamKind::Int);
        assert_eq!(port.default.as_deref(), Some("8000"));
        assert!(!port.required);

        let name = &s.params[6];
        assert_eq!(name.kind, ParamKind::Str);
        assert!(name.required);
        assert_eq!(name.widget(), Widget::Text);

        let flag = &s.params[7];
        assert_eq!(flag.kind, ParamKind::Bool);
        assert_eq!(flag.default.as_deref(), Some("false"));
    }

    #[test]
    fn parses_slash_comments() {
        let s =
            parse("// @description js style\n// @param x - cross language\nlet x = 1;\n").unwrap();
        assert_eq!(s.description, "js style");
        assert_eq!(s.params.len(), 1);
        assert_eq!(s.params[0].name, "x");
    }

    #[test]
    fn falls_back_to_first_code_line_for_description() {
        let s = parse("#!/bin/sh\necho hello world\n").unwrap();
        assert_eq!(s.description, "echo hello world");
    }

    #[test]
    fn rejects_param_typo() {
        // `@paramm` is a bare flag named `paramm`, but its spec still fails to
        // parse as a name — the typo is reported either way.
        let err = parse("# @paramm name - oops\n").unwrap_err();
        assert!(err.contains("invalid name"), "{err}");
    }

    #[test]
    fn rejects_duplicate_param() {
        let err = parse("# @param a - one\n# @param a - two\n").unwrap_err();
        assert!(err.contains("duplicate parameter `a`"), "{err}");
        // dashes don't hide a duplicate: `@force` and `@--force` collide
        let err = parse("# @param force - x\n# @--force - y\n").unwrap_err();
        assert!(err.contains("duplicate parameter"), "{err}");
    }

    #[test]
    fn rejects_bad_type() {
        let err = parse("# @param n:date - when\n").unwrap_err();
        assert!(err.contains("unknown type `:date`"), "{err}");
    }

    #[test]
    fn rejects_default_outside_choices() {
        let err = parse("# @param c ? a | b - choice\n# @param c - dup\n").unwrap_err();
        assert!(err.contains("duplicate"), "{err}");
        let err = parse_param("c = z ? a | b", ParamStyle::Value).unwrap_err();
        assert!(err.contains("not one of the choices"), "{err}");
    }

    #[test]
    fn validates_values() {
        let s = parse("# @param n:int - number\n# @param c ? a | b - choice\n").unwrap();
        let ok = vec!["42".to_string(), "a".to_string()];
        assert!(s.validate(&ok).is_ok());

        let bad = vec!["abc".to_string(), "a".to_string()];
        let err = s.validate(&bad).unwrap_err();
        assert!(err.contains("must be an integer"), "{err}");

        let bad = vec!["42".to_string(), "z".to_string()];
        let err = s.validate(&bad).unwrap_err();
        assert!(err.contains("must be one of"), "{err}");

        let missing = vec!["".to_string(), "a".to_string()];
        let err = s.validate(&missing).unwrap_err();
        assert!(err.contains("`n` is required"), "{err}");
    }

    #[test]
    fn validates_booleans() {
        let s = parse("# @flag - f\n").unwrap();
        assert!(s.validate(&["true".to_string()]).is_ok());
        assert!(s.validate(&["NO".to_string()]).is_ok());
        let err = s.validate(&["maybe".to_string()]).unwrap_err();
        assert!(err.contains("must be true or false"), "{err}");
    }

    #[test]
    fn rejects_invalid_names() {
        assert!(is_valid_name("name"));
        assert!(is_valid_name("my-param_2"));
        assert!(is_valid_name("-v"));
        assert!(is_valid_name("--long-flag"));
        assert!(!is_valid_name("2bad"));
        assert!(!is_valid_name(""));
        assert!(!is_valid_name("-"));
        assert!(!is_valid_name("--"));
        assert!(!is_valid_name("has space"));
        let err = parse("# @param has space - desc\n").unwrap_err();
        assert!(err.contains("invalid name"), "{err}");
    }
}
