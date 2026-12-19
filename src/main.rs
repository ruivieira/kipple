//! kipple — snippet manager.
//!
//! Every snippet is an executable file whose comments declare parameters —
//! passed to the snippet as CLI arguments when it runs. Interactive mode is
//! a TUI: fuzzy picker → parameter form → execute.

mod args;
mod exec;
mod fuzzy;
mod snippet;
mod tui;

use std::collections::HashMap;
use std::fs;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};

use snippet::{Param, Snippet};

#[derive(Parser)]
#[command(
    name = "kipple",
    version,
    about = "Snippet manager: every snippet is an executable file whose parameters are passed as CLI arguments",
    after_help = "Snippet format (any full-line `#` or `//` comment):\n  # @description what the snippet does\n  # @param name - text value, passed as an argument\n  # @param --port:int = 8000 - dashed names become flags\n  # @param mode ? fast | safe - choices render as a select\n  # @force - bare names are checkboxes, passed when checked\n  # @param --dir = $PWD - defaults expand $NAME / ${NAME} from the environment\n\nParameters are passed to the snippet as CLI arguments; the body is not\nsubstituted (a leftover {{name}} prints a warning).\n\nExamples:\n  kipple                      interactive picker\n  kipple init                 create the snippets directory with examples\n  kipple list                 list snippets\n  kipple run greet -p name=Ada\n  kipple show greet -p name=Ada\n  kipple run greet -- --loud  extra args are appended"
)]
struct Cli {
    /// Snippet directory (env: KIPPLE_DIR)
    #[arg(long, global = true, value_name = "DIR")]
    dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// List snippets
    List,
    /// Run a snippet by name (prompts for missing parameters)
    Run {
        /// Snippet name (file name without extension)
        name: String,
        /// Parameter value, repeatable (KEY=VALUE)
        #[arg(short = 'p', long = "param", value_name = "KEY=VALUE")]
        params: Vec<String>,
        /// Print the command instead of executing it
        #[arg(long)]
        print: bool,
        /// Extra arguments passed to the snippet (use -- to separate)
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Print the command line a snippet would run with
    Show {
        /// Snippet name (file name without extension)
        name: String,
        /// Parameter value, repeatable (KEY=VALUE)
        #[arg(short = 'p', long = "param", value_name = "KEY=VALUE")]
        params: Vec<String>,
    },
    /// Create the snippets directory with example snippets
    Init,
    /// Print the snippets directory path
    Path,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match app(&cli) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("kipple: {err:#}");
            ExitCode::from(1)
        }
    }
}

fn app(cli: &Cli) -> Result<ExitCode> {
    let dir = cli
        .dir
        .clone()
        .or_else(|| std::env::var_os("KIPPLE_DIR").map(PathBuf::from))
        .unwrap_or_else(default_dir);

    match &cli.command {
        Some(Command::Path) => println!("{}", dir.display()),
        Some(Command::Init) => init(&dir)?,
        Some(Command::List) => list(&dir)?,
        Some(Command::Show { name, params }) => show(&dir, name, params)?,
        Some(Command::Run {
            name,
            params,
            print,
            args: extra_args,
        }) => return run_one(&dir, name, params, *print, extra_args),
        None => return interactive(&dir),
    }
    Ok(ExitCode::SUCCESS)
}

fn default_dir() -> PathBuf {
    if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
        if !x.is_empty() {
            return PathBuf::from(x).join("kipple").join("snippets");
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("kipple")
        .join("snippets")
}

fn ensure_dir(dir: &Path) -> Result<()> {
    if !dir.exists() {
        bail!(
            "no snippets directory at {} — run `kipple init`",
            dir.display()
        );
    }
    Ok(())
}

fn report(errors: &[String]) {
    for e in errors {
        eprintln!("kipple: {e}");
    }
}

fn warn(warnings: &[String]) {
    for w in warnings {
        eprintln!("kipple: warning: {w}");
    }
}

fn parse_params(pairs: &[String]) -> Result<HashMap<String, String>> {
    let mut map = HashMap::new();
    for pair in pairs {
        let Some((k, v)) = pair.split_once('=') else {
            bail!("`{pair}` must be KEY=VALUE");
        };
        if k.is_empty() {
            bail!("`{pair}` must be KEY=VALUE");
        }
        map.insert(k.to_string(), v.to_string());
    }
    Ok(map)
}

/// Find a parameter by name; `-p` keys may drop the leading dashes of a flag
/// (`-p force=true` matches `@--force`).
fn find_param<'a>(sn: &'a Snippet, key: &str) -> Option<&'a Param> {
    sn.params.iter().find(|p| p.name == key).or_else(|| {
        sn.params
            .iter()
            .find(|p| p.name.trim_start_matches('-') == key)
    })
}

fn check_unknown(sn: &Snippet, given: &HashMap<String, String>) -> Result<()> {
    for key in given.keys() {
        if find_param(sn, key).is_none() {
            bail!("snippet `{}` has no parameter `{}`", sn.name, key);
        }
    }
    Ok(())
}

/// Values for every parameter: `given`, else the declared default, else empty.
fn base_values(sn: &Snippet, given: &HashMap<String, String>) -> Vec<String> {
    sn.params
        .iter()
        .map(|p| {
            given
                .get(&p.name)
                .or_else(|| given.get(p.name.trim_start_matches('-')))
                .cloned()
                .or_else(|| p.default.clone())
                .unwrap_or_default()
        })
        .collect()
}

fn missing_names(sn: &Snippet, values: &[String]) -> Vec<String> {
    sn.params
        .iter()
        .zip(values)
        .filter(|(p, v)| p.required && v.trim().is_empty())
        .map(|(p, _)| p.name.clone())
        .collect()
}

fn validate(sn: &Snippet, values: &[String]) -> Result<()> {
    let missing = missing_names(sn, values);
    if !missing.is_empty() {
        bail!(
            "missing required parameters for `{}`: {}",
            sn.name,
            missing.join(", ")
        );
    }
    sn.validate(values).map_err(|e| anyhow!("{e}"))
}

/// `given` + defaults, checked for unknown names and validity.
fn compose_values(sn: &Snippet, given: &HashMap<String, String>) -> Result<Vec<String>> {
    check_unknown(sn, given)?;
    let values = base_values(sn, given);
    validate(sn, &values)?;
    Ok(values)
}

fn find<'a>(snippets: &'a [Snippet], name: &str) -> Result<&'a Snippet> {
    if let Some(s) = snippets.iter().find(|s| s.name == name) {
        return Ok(s);
    }
    if let Some(s) = snippets.iter().find(|s| s.name.eq_ignore_ascii_case(name)) {
        return Ok(s);
    }
    if snippets.is_empty() {
        bail!("no snippets found — run `kipple init` to create some");
    }
    let mut best: Vec<(i32, &Snippet)> = snippets
        .iter()
        .filter_map(|s| fuzzy::score(name, &s.name).map(|sc| (sc, s)))
        .collect();
    best.sort_by(|a, b| b.0.cmp(&a.0));
    let suggestions: Vec<&str> = best.iter().take(3).map(|(_, s)| s.name.as_str()).collect();
    if suggestions.is_empty() {
        bail!("no snippet named `{name}`");
    }
    bail!(
        "no snippet named `{name}` — did you mean {}?",
        suggestions.join(", ")
    )
}

fn list(dir: &Path) -> Result<()> {
    ensure_dir(dir)?;
    let (snippets, errors) = snippet::load(dir);
    report(&errors);
    if snippets.is_empty() {
        println!(
            "no snippets in {} — run `kipple init` to create examples",
            dir.display()
        );
        return Ok(());
    }
    let width = snippets.iter().map(|s| s.name.len()).max().unwrap_or(0);
    for s in &snippets {
        println!("{:width$}  {}", s.name, s.description, width = width);
    }
    Ok(())
}

const EXAMPLES: &[(&str, &str)] = &[
    ("greet.sh", include_str!("../assets/greet.sh")),
    ("serve.py", include_str!("../assets/serve.py")),
    ("palindrome.raku", include_str!("../assets/palindrome.raku")),
    ("base64.sh", include_str!("../assets/base64.sh")),
];

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)?.permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms)?;
    Ok(())
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<()> {
    Ok(())
}

fn init(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let mut created = Vec::new();
    let mut kept = Vec::new();
    for (name, content) in EXAMPLES {
        let path = dir.join(name);
        if path.exists() {
            kept.push(*name);
            continue;
        }
        fs::write(&path, content).with_context(|| format!("cannot write {}", path.display()))?;
        make_executable(&path)?;
        created.push(*name);
    }
    println!("snippets directory: {}", dir.display());
    for name in &created {
        println!("  created  {name}");
    }
    if !kept.is_empty() {
        println!("  kept     {}", kept.join(", "));
    }
    if created.is_empty() {
        println!("  nothing new to create");
    }
    Ok(())
}

fn show(dir: &Path, name: &str, params: &[String]) -> Result<()> {
    ensure_dir(dir)?;
    let (snippets, errors) = snippet::load(dir);
    report(&errors);
    let sn = find(&snippets, name)?;
    let given = parse_params(params)?;
    let values = compose_values(sn, &given)?;
    let argv = args::build_args(&sn.params, &values);
    warn(&args::leftover_placeholders(&sn.body));
    println!("{}", args::display_command(&sn.path, &argv));
    Ok(())
}

fn run_one(
    dir: &Path,
    name: &str,
    params: &[String],
    print: bool,
    extra_args: &[String],
) -> Result<ExitCode> {
    ensure_dir(dir)?;
    let (snippets, errors) = snippet::load(dir);
    report(&errors);
    let sn = find(&snippets, name)?;
    let given = parse_params(params)?;
    check_unknown(sn, &given)?;

    let base = base_values(sn, &given);
    let missing = missing_names(sn, &base);
    let values = if missing.is_empty() {
        validate(sn, &base)?;
        base
    } else if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        bail!(
            "missing required parameters for `{}`: {} (pass -p KEY=VALUE)",
            sn.name,
            missing.join(", ")
        )
    } else {
        // Prompt for the missing parameters in the TUI.
        let mut tui = tui::Tui::new().map_err(|e| anyhow!("{e}"))?;
        let formed = tui.form(sn, &given);
        tui.restore().map_err(|e| anyhow!("{e}"))?;
        match formed.map_err(|e| anyhow!("{e}"))? {
            tui::FormOutcome::Submit(v) => v,
            _ => return Ok(ExitCode::from(130)), // aborted
        }
    };

    let mut argv = args::build_args(&sn.params, &values);
    argv.extend(extra_args.iter().cloned());
    warn(&args::leftover_placeholders(&sn.body));
    if print {
        println!("{}", args::display_command(&sn.path, &argv));
        return Ok(ExitCode::SUCCESS);
    }
    let code = exec::execute(&sn.path, &argv).map_err(|e| anyhow!("{e}"))?;
    Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)))
}

/// Interactive mode: picker → form → execute, then exit so the snippet's
/// output stays on the normal screen instead of returning to the picker.
fn interactive(dir: &Path) -> Result<ExitCode> {
    ensure_dir(dir)?;
    let (snippets, errors) = snippet::load(dir);
    report(&errors);
    if snippets.is_empty() {
        println!(
            "no snippets in {} — run `kipple init` to create examples",
            dir.display()
        );
        return Ok(ExitCode::SUCCESS);
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        bail!("interactive mode needs a TTY — use `kipple list` or `kipple run <name>`");
    }

    let mut tui = tui::Tui::new().map_err(|e| anyhow!("{e}"))?;
    let (sn, values) = loop {
        let picked = tui.pick(&snippets, errors.len());
        let idx = match picked {
            Ok(Some(i)) => i,
            Ok(None) => {
                tui.restore().ok();
                return Ok(ExitCode::SUCCESS);
            }
            Err(e) => {
                tui.restore().ok();
                bail!("{e}");
            }
        };

        let sn = &snippets[idx];
        if sn.params.is_empty() {
            tui.restore().map_err(|e| anyhow!("{e}"))?;
            break (sn, Vec::new());
        }
        match tui.form(sn, &HashMap::new()) {
            Ok(tui::FormOutcome::Submit(v)) => {
                tui.restore().map_err(|e| anyhow!("{e}"))?;
                break (sn, v);
            }
            Ok(tui::FormOutcome::Back) => continue,
            Ok(tui::FormOutcome::Quit) => {
                tui.restore().ok();
                return Ok(ExitCode::SUCCESS);
            }
            Err(e) => {
                tui.restore().ok();
                bail!("{e}");
            }
        }
    };

    let argv = args::build_args(&sn.params, &values);
    warn(&args::leftover_placeholders(&sn.body));
    let code = exec::execute(&sn.path, &argv).map_err(|e| anyhow!("{e}"))?;
    Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)))
}
