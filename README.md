# kipple

<div align="center">
  <img src="images/retrofuturism.jpg" alt="En l'an 2000 — a couple listening to the Gazette phonograph, 1910 retrofuturistic postcard by Villemard" width="360">
</div>

<div align="center">
  <a href="https://crates.io/crates/kipple"><img src="https://img.shields.io/crates/v/kipple.svg" alt="crates.io version"></a>
  <a href="https://github.com/ruivieira/kipple/actions/workflows/ci.yml"><img src="https://github.com/ruivieira/kipple/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a>
</div>

Snippet manager: **every snippet is an executable file** whose declared
parameters are passed to it as command-line arguments.

Each snippet is a normal script — bash, Python, Raku, anything with a
shebang. Its comments declare the parameters, the TUI asks for the values,
and the script is executed with those values as arguments.

## Install

```sh
cargo install --path .
```

## Quick start

```sh
kipple init     # create ~/.config/kipple/snippets with examples
kipple          # interactive: pick → fill form → run, then exit with its output
```

A snippet looks like this:

```bash
#!/usr/bin/env bash
# @description Greet someone, with language-specific punctuation
# @param name - Who to greet
# @--greeting = Hello - Greeting word (English only)
# @--lang ? en | fr | es - Language
greeting=Hello
lang=en
while [ $# -gt 0 ]; do
  case "$1" in
    --greeting) greeting=$2; shift 2 ;;
    --lang) lang=$2; shift 2 ;;
    *) name=$1; shift ;;
  esac
done
echo "$greeting, ${name:-there}!"
```

Running it through kipple shows a form for `name`, `greeting` and `lang`;
whatever is entered becomes the script's arguments:

```sh
$ kipple run greet -p name=Ada
Hello, Ada!          # ran as: greet.sh Ada --greeting Hello --lang en
```

## Snippet format

Directives go in full-line `#` or `//` comments anywhere in the file:

| Directive | Form widget | Argument passed |
|---|---|---|
| `# @description ...` | — (shown in the picker) | — |
| `# @param name - ...` | text field (required) | `name value` → just `value` |
| `# @param name = default - ...` | text field with default | `value` |
| `# @param name ? a \| b - ...` | select | `value` |
| `# @param name:int - ...` | typed text (`string`, `int`, `float`, `bool`) | `value` |
| `# @param name? - ...` | optional text (empty allowed) | skipped when empty |
| `# @force` (bare) | **checkbox** | `force` when checked |
| `# @--force` (bare) | **checkbox** | `--force` when checked |
| `# @--lang ? en \| fr - ...` | select | `--lang fr` |
| `# @--port:int = 8000 - ...` | text field with default | `--port 8000` |
| `# @--json - ...` (bare, with default `= true`) | checkbox, pre-checked | `--json` when checked |

**The rule for argument shape:** names written with `-`/`--` become flags —
a checkbox passes just the flag, a value passes `flag value`. Bare names
pass positionally — a text field passes just its value, a checked checkbox
passes its name.

**The rule for the widget:** `@param …` gives a value field (text, or select
when it has `?choices`). A bare `@name …` gives a checkbox — unless it has
`?choices` (select) or a non-boolean `= default` (text field).

Combine the modifiers: `# @--count?:int = 1 - How often`. The description
lives after ` - ` (or directly after the name: `# @param note A note`).
Parameter names are letters, digits, `_` and `-`; flags may start with `-`.

A `= default` value expands `$NAME` and `${NAME}` from the environment when
the snippet is read, so `# @param --dir = $PWD - Directory` prefills the form
with the directory kipple was started in (and `kipple show` prints the
resolved path). An unset variable and any `$` that does not start a name stay
literal — `$1`, `${bad-name}` and a trailing `$` are untouched.

There is **no `{{...}}` substitution** — the body runs as-is. A leftover
`{{name}}` in the body prints a warning so old templates are easy to spot.

## CLI

```text
kipple                      interactive picker (default command)
kipple list                 list snippets with descriptions
kipple init                 create the snippets directory with examples
kipple path                 print the snippets directory
kipple run <name> [opts]    run a snippet; prompts (TUI) for missing params
kipple show <name> [opts]   print the command line, never executes
```

Options:

```text
--dir <DIR>       snippet directory (env: KIPPLE_DIR;
                  default: ~/.config/kipple/snippets, or $XDG_CONFIG_HOME/kipple/snippets)
-p, --param K=V   parameter value, repeatable (flag keys may drop the
                  dashes: -p force=true sets @--force)
--print           (run) print the command instead of executing
-- <args>         extra arguments appended to the snippet's command line
```

Without a TTY, `run` fails instead of prompting, so scripts stay
predictable: `kipple run greet -p name=Ada`.

## TUI keys

```text
Picker   type to filter · ↑/↓ (or ctrl-n/p) move · enter select · esc quit
Form     enter next field (submits on the last) · tab next · ↑/↓ fields
         ←/→ move the cursor, cycle a choice, toggle a checkbox
         space toggle a checkbox · ctrl+u clear field
         esc back to the picker · ctrl+c quit
```

Running a snippet exits kipple: the alternate screen is restored first, so the
snippet's output and interactive prompts stay on the normal screen like any
other command.

## How execution works

The snippet file itself is executed with the built arguments and inherited
stdio — nothing is rewritten. Files with a shebang run directly (they must
be executable); a `.sh`/`.bash` file without one runs under `sh`. Exit codes
and signals are propagated (`128 + signal`).

## Examples

`kipple init` installs four snippets:

- `greet.sh` — positional value, a defaulted flag, a choice flag
- `serve.py` — `--port` (int) and `--bind` flags parsed with argparse
- `palindrome.raku` — a positional value
- `base64.sh` — a positional value plus a `--wrap` checkbox

## Tests

```sh
cargo test                  # unit + CLI integration tests
python3 tests/tui_smoke.py  # drives the real TUI through a pty
```

## License

AGPL-3.0-or-later

Header image: *En l'an 2000* ("Audio journal" / *Hearing the Newspaper*),
Villemard, 1910 — public domain, via
[Wikimedia Commons](https://commons.wikimedia.org/wiki/File:France_in_XXI_Century._Audio_journal.jpg).
