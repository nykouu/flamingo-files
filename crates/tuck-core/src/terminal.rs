// SPDX-License-Identifier: GPL-3.0-or-later
//! "Open in Terminal": pick an installed terminal and the flag that sets its
//! working folder. The process's current directory is set too, which covers
//! terminals without such a flag.

use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
}

/// (binary, how to pass the folder)
const KNOWN: &[(&str, Flag)] = &[
    ("ptyxis", Flag::Eq("--working-directory")),
    ("kgx", Flag::Eq("--working-directory")),
    ("gnome-terminal", Flag::Eq("--working-directory")),
    ("konsole", Flag::Sep("--workdir")),
    ("xfce4-terminal", Flag::Eq("--working-directory")),
    ("mate-terminal", Flag::Eq("--working-directory")),
    ("lxterminal", Flag::Eq("--working-directory")),
    ("qterminal", Flag::Sep("-w")),
    ("tilix", Flag::Eq("--working-directory")),
    ("terminator", Flag::Eq("--working-directory")),
    ("kitty", Flag::Sep("--directory")),
    ("alacritty", Flag::Sep("--working-directory")),
    ("foot", Flag::Eq("--working-directory")),
    ("wezterm", Flag::Wezterm),
    ("ghostty", Flag::Eq("--working-directory")),
    ("x-terminal-emulator", Flag::None),
    ("xterm", Flag::None),
];

#[derive(Debug, Clone, Copy)]
enum Flag {
    Eq(&'static str),
    Sep(&'static str),
    Wezterm,
    None,
}

fn args_for(flag: Flag, dir: &Path) -> Vec<String> {
    let d = dir.to_string_lossy().into_owned();
    match flag {
        Flag::Eq(f) => vec![format!("{f}={d}")],
        Flag::Sep(f) => vec![f.to_string(), d],
        Flag::Wezterm => vec!["start".into(), "--cwd".into(), d],
        Flag::None => vec![],
    }
}

/// The default terminal list's files (xdg-terminal-exec's: Flamingo's
/// Settings › Apps › Default Apps › Terminal writes it): for each desktop
/// name `<desktop>-xdg-terminals.list`, then `xdg-terminals.list`, in the
/// user's config folder, then the system's.
pub fn list_files(desktop: Option<&str>) -> Vec<std::path::PathBuf> {
    let mut dirs = vec![crate::paths::config_home()];
    let conf = std::env::var("XDG_CONFIG_DIRS").unwrap_or_else(|_| "/etc/xdg".into());
    dirs.extend(std::env::split_paths(&conf));
    let names: Vec<String> = desktop
        .unwrap_or("")
        .split(':')
        .filter(|d| !d.is_empty())
        .map(|d| format!("{}-xdg-terminals.list", d.to_ascii_lowercase()))
        .chain(["xdg-terminals.list".to_string()])
        .collect();
    dirs.iter().flat_map(|d| names.iter().map(move |n| d.join(n))).collect()
}

/// A terminal list's desktop file IDs, in order (comments, blank lines
/// and "+"/"-" lines skipped; an ID's ":action" dropped).
pub fn list_ids(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with(['#', '+', '-']))
        .map(|l| l.split(':').next().unwrap_or(l).to_string())
        .collect()
}

/// Choose a terminal. Order: `$TERMINAL`, the default terminals (`chosen`:
/// their programs, from the desktop's terminal list), the desktop's own
/// terminal, then the list above. `installed` reports whether a binary is
/// on `$PATH`.
pub fn command_for(
    dir: &Path,
    env_terminal: Option<&str>,
    chosen: &[String],
    desktop: Option<&str>,
    installed: &dyn Fn(&str) -> bool,
) -> Option<Command> {
    if let Some(t) = env_terminal.map(str::trim).filter(|t| !t.is_empty()) {
        let bin = Path::new(t).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let flag = KNOWN.iter().find(|(b, _)| *b == bin).map(|(_, f)| *f).unwrap_or(Flag::None);
        return Some(Command { program: t.to_string(), args: args_for(flag, dir) });
    }
    for t in chosen {
        let bin = Path::new(t).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if installed(&bin) || (t.starts_with('/') && Path::new(t).exists()) {
            let flag = KNOWN.iter().find(|(b, _)| *b == bin).map(|(_, f)| *f).unwrap_or(Flag::None);
            return Some(Command { program: t.clone(), args: args_for(flag, dir) });
        }
    }
    let desktop = desktop.unwrap_or("").to_ascii_lowercase();
    let preferred: &[&str] = if desktop.contains("kde") {
        &["konsole"]
    } else if desktop.contains("xfce") {
        &["xfce4-terminal"]
    } else if desktop.contains("mate") {
        &["mate-terminal"]
    } else if desktop.contains("lxqt") {
        &["qterminal"]
    } else if desktop.contains("lxde") {
        &["lxterminal"]
    } else if desktop.contains("gnome") || desktop.contains("unity") {
        &["ptyxis", "kgx", "gnome-terminal"]
    } else {
        &[]
    };
    let order = preferred.iter().copied().chain(KNOWN.iter().map(|(b, _)| *b));
    for bin in order {
        if installed(bin) {
            let flag = KNOWN.iter().find(|(b, _)| *b == bin).map(|(_, f)| *f).unwrap_or(Flag::None);
            return Some(Command { program: bin.to_string(), args: args_for(flag, dir) });
        }
    }
    None
}

/// Is `bin` an executable on `$PATH`?
pub fn on_path(bin: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(path) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&path).any(|d| {
        std::fs::metadata(d.join(bin)).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    })
}

/// TryExec-style check: an absolute path that is executable, or a program
/// name found on PATH.
pub fn on_path_or_abs(bin: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    if bin.starts_with('/') {
        return std::fs::metadata(bin).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    }
    on_path(bin)
}

// ------------------------------------------------------------ scripts

/// How a terminal is told to run a command: after a flag (or `--`) as
/// separate words, as the words alone, or as one string after a flag.
enum Exec {
    Words(&'static str),
    Bare,
    Line(&'static str),
}

fn exec_style(bin: &str) -> Exec {
    match bin {
        "ptyxis" | "kgx" | "gnome-terminal" | "wezterm" => Exec::Words("--"),
        "xfce4-terminal" | "mate-terminal" | "terminator" => Exec::Words("-x"),
        "kitty" | "foot" => Exec::Bare,
        "lxterminal" | "qterminal" | "tilix" => Exec::Line("-e"),
        _ => Exec::Words("-e"),
    }
}

/// `terminal` (from `command_for`) running `argv` in its folder.
pub fn with_command(terminal: Command, argv: &[String]) -> Command {
    let bin = Path::new(&terminal.program).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut c = terminal;
    match exec_style(&bin) {
        Exec::Words(flag) => {
            c.args.push(flag.into());
            c.args.extend(argv.iter().cloned());
        }
        Exec::Bare => c.args.extend(argv.iter().cloned()),
        Exec::Line(flag) => {
            c.args.push(flag.into());
            c.args.push(argv.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "));
        }
    }
    c
}

/// A word as the shell reads it back: plain when safe, else in single
/// quotes.
pub fn quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./+=:@%,".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// Programs for scripts that name none (or aren't executable), by suffix.
const INTERPRETERS: &[(&str, &str)] = &[
    ("sh", "bash"),
    ("bash", "bash"),
    ("zsh", "zsh"),
    ("fish", "fish"),
    ("py", "python3"),
    ("pl", "perl"),
    ("rb", "ruby"),
    ("lua", "lua"),
];

/// A file to run rather than to read: a known script suffix, or text that
/// starts with `#!`. `head` is the file's first bytes.
pub fn is_script(name: &str, head: &[u8]) -> bool {
    let ext = crate::entry::extension_of(name);
    INTERPRETERS.iter().any(|(e, _)| *e == ext) || head.starts_with(b"#!")
}

/// A file with no extension to run like a script (in the terminal, typed
/// in for Enter): a program (ELF) or a file marked executable. One that is
/// neither (README, LICENSE, Makefile) opens as it did.
pub fn is_program(name: &str, head: &[u8], executable: bool) -> bool {
    let bare = crate::entry::extension_of(name).is_empty();
    bare && (head.starts_with(b"\x7fELF") || executable)
}

/// The command that runs a script from its own folder, as typed: `./name`
/// when it is executable and says its interpreter (`#!`), else that
/// interpreter (from `#!`, then the suffix) with `./name`.
pub fn script_command(name: &str, executable: bool, head: &[u8]) -> String {
    let file = quote(&format!("./{name}"));
    let shebang = head.strip_prefix(b"#!").map(|l| {
        let l = &l[..l.iter().position(|&b| b == b'\n').unwrap_or(l.len())];
        String::from_utf8_lossy(l).trim().to_string()
    });
    if executable && shebang.is_some() {
        return file;
    }
    // (a program: as it is, or made runnable first)
    if head.starts_with(b"\x7fELF") {
        return if executable { file } else { format!("chmod +x {file} && {file}") };
    }
    // "#!/usr/bin/env python3" → python3, "#!/bin/bash -e" → bash
    let from_bang = shebang.and_then(|l| {
        let mut words = l.split_whitespace();
        let first = words.next()?;
        let prog = if first.ends_with("/env") { words.find(|w| !w.starts_with('-'))? } else { first };
        Some(Path::new(prog).file_name()?.to_string_lossy().into_owned())
    });
    let ext = crate::entry::extension_of(name);
    let prog = from_bang.or_else(|| INTERPRETERS.iter().find(|(e, _)| *e == ext).map(|(_, p)| p.to_string()));
    match prog {
        Some(p) => format!("{p} {file}"),
        None => file,
    }
}

/// The line typed in for the user, in their own shell (`PREFILL_VAR`)
pub const PREFILL_VAR: &str = "FLAMINGO_FILES_PREFILL";

/// What the terminal runs to offer a line ready to edit in the user's own
/// shell (`shell`, their login shell's path), with its own startup files
/// read first: the line is in `PREFILL_VAR`, and Enter runs it. fish takes
/// it from an init command; bash and zsh from small startup files in
/// `rc_dir` (`prefill_files`) that read the user's own and then type the
/// line in. Another shell: None (use `prefilled`).
pub fn prefilled_in(shell: &str, rc_dir: &Path) -> Option<Vec<String>> {
    let name = Path::new(shell).file_name()?.to_string_lossy().into_owned();
    let dir = rc_dir.to_string_lossy().into_owned();
    match name.as_str() {
        // (on the first prompt: config.fish has been read by then)
        "fish" => Some(vec![
            shell.into(),
            "-C".into(),
            format!("function __flamingo_prefill --on-event fish_prompt; functions -e __flamingo_prefill; commandline -r -- \"${PREFILL_VAR}\"; set -e {PREFILL_VAR}; end"),
        ]),
        "bash" => Some(vec![shell.into(), "--rcfile".into(), format!("{dir}/bashrc"), "-i".into()]),
        // (zsh reads its startup files from ZDOTDIR: ours, which reads theirs)
        "zsh" => Some(vec!["env".into(), format!("ZDOTDIR={dir}/zsh"), shell.into(), "-i".into()]),
        _ => None,
    }
}

/// The startup files `prefilled_in` points bash and zsh at, to write in
/// `rc_dir`: (path in it, text)
pub fn prefill_files() -> Vec<(&'static str, String)> {
    // bash: ~/.bashrc, then the line put in the history and typed in (the
    // terminal's answer to a status request, \e[0n, is bound to type it)
    let bash = r#"[ -f ~/.bashrc ] && . ~/.bashrc
if [ -n "$VAR" ]; then
  history -s "$VAR"
  __ff=$(printf '%s' "$VAR" | sed 's/[\\"]/\\&/g')
  bind "\"\\e[0n\": \"$__ff\""
  printf '\e[5n'
  unset VAR __ff
fi
"#;
    // zsh: their own ZDOTDIR's files (FLAMINGO_FILES_ZDOTDIR: the one they
    // had), then the line on the editing buffer stack
    let zshenv = r#"__ff_dir=$ZDOTDIR
ZDOTDIR=${FLAMINGO_FILES_ZDOTDIR:-$HOME}
[ -f "$ZDOTDIR/.zshenv" ] && . "$ZDOTDIR/.zshenv"
ZDOTDIR=$__ff_dir
unset __ff_dir
"#;
    let zshrc = r#"ZDOTDIR=${FLAMINGO_FILES_ZDOTDIR:-$HOME}
unset FLAMINGO_FILES_ZDOTDIR
[ -f "$ZDOTDIR/.zshrc" ] && . "$ZDOTDIR/.zshrc"
[ -n "$VAR" ] && print -z -- "$VAR"
unset VAR
"#;
    [("bashrc", bash), ("zsh/.zshenv", zshenv), ("zsh/.zshrc", zshrc)].into_iter().map(|(n, t)| (n, t.replace("VAR", PREFILL_VAR))).collect()
}

/// What the terminal runs to offer `line` ready to edit where the user's
/// shell is none of those: bash's line editor starts with it typed in,
/// Enter runs it, and the user's own shell takes over afterwards.
pub fn prefilled(line: &str) -> Vec<String> {
    vec![
        "bash".into(),
        "-c".into(),
        r#"read -e -r -p "$ " -i "$1" cmd && history -s "$cmd" && eval "$cmd"; exec "${SHELL:-bash}""#.into(),
        "flamingo-files".into(),
        line.into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_env_then_desktop_then_list() {
        let dir = Path::new("/home/u/My Docs");
        let all = |_: &str| true;
        let c = command_for(dir, Some("kitty"), &[], Some("GNOME"), &all).unwrap();
        assert_eq!(c.args, ["--directory", "/home/u/My Docs"]);
        let c = command_for(dir, None, &[], Some("KDE"), &all).unwrap();
        assert_eq!(c.program, "konsole");
        assert_eq!(c.args, ["--workdir", "/home/u/My Docs"]);
        let c = command_for(dir, None, &[], Some("ubuntu:GNOME"), &all).unwrap();
        assert_eq!(c.program, "ptyxis");
        assert_eq!(c.args, ["--working-directory=/home/u/My Docs"]);
        let only_xterm = |b: &str| b == "xterm";
        let c = command_for(dir, None, &[], Some("sway"), &only_xterm).unwrap();
        assert_eq!((c.program.as_str(), c.args.len()), ("xterm", 0));
        assert!(command_for(dir, None, &[], None, &|_| false).is_none());
        let c = command_for(dir, None, &[], None, &|b| b == "wezterm").unwrap();
        assert_eq!(c.args, ["start", "--cwd", "/home/u/My Docs"]);
        // the default terminal (Settings › Apps) comes before the desktop's
        let c = command_for(dir, None, &["missing".into(), "kitty".into()], Some("KDE"), &all).unwrap();
        assert_eq!(c.program, "missing");
        let c = command_for(dir, None, &["missing".into(), "kitty".into()], Some("KDE"), &|b| b != "missing").unwrap();
        assert_eq!((c.program.as_str(), c.args[0].as_str()), ("kitty", "--directory"));
        assert_eq!(list_ids("# x\nkitty.desktop\n\n-foot.desktop\norg.gnome.Ptyxis.desktop:new-window\n"), ["kitty.desktop", "org.gnome.Ptyxis.desktop"]);
    }

    #[test]
    fn scripts() {
        assert!(is_script("build.sh", b"echo hi"));
        assert!(is_script("tool", b"#!/usr/bin/env python3\n"));
        assert!(!is_script("notes.txt", b"hello"));
        assert!(!is_script("app", b"\x7fELF"));
        assert_eq!(script_command("build.sh", true, b"#!/bin/bash\n"), "./build.sh");
        assert_eq!(script_command("build.sh", false, b"#!/bin/bash -e\n"), "bash ./build.sh");
        assert_eq!(script_command("t.py", false, b"#!/usr/bin/env -S python3 -u\n"), "python3 ./t.py");
        assert_eq!(script_command("my tool.py", true, b"import x"), "python3 './my tool.py'");
        assert_eq!(script_command("odd", false, b"#!"), "./odd");
        assert_eq!(quote("it's"), r"'it'\''s'");
        let t = Command { program: "/usr/bin/alacritty".into(), args: vec!["--working-directory".into(), "/d".into()] };
        let c = with_command(t, &["bash".into(), "-c".into(), "x y".into()]);
        assert_eq!(c.args, ["--working-directory", "/d", "-e", "bash", "-c", "x y"]);
        let c = with_command(Command { program: "kitty".into(), args: vec![] }, &["ls".into()]);
        assert_eq!(c.args, ["ls"]);
        let c = with_command(Command { program: "tilix".into(), args: vec![] }, &["echo".into(), "a b".into()]);
        assert_eq!(c.args, ["-e", "echo 'a b'"]);
        assert_eq!(prefilled("./x.sh")[4], "./x.sh");
        assert!(is_program("tool", b"\x7fELF\x02", false));
        assert!(is_program("run-me", b"echo hi", true));
        assert!(!is_program("README", b"# Read me", false));
        assert!(!is_program("tool.png", b"\x7fELF", true));
        assert_eq!(script_command("tool", false, b"\x7fELF"), "chmod +x ./tool && ./tool");
        assert_eq!(script_command("tool", true, b"\x7fELF"), "./tool");
        let d = Path::new("/run/u/ff");
        assert_eq!(prefilled_in("/bin/fish", d).unwrap()[1], "-C");
        assert_eq!(prefilled_in("/usr/bin/bash", d).unwrap()[2], "/run/u/ff/bashrc");
        assert_eq!(prefilled_in("/bin/zsh", d).unwrap()[1], "ZDOTDIR=/run/u/ff/zsh");
        assert!(prefilled_in("/bin/nu", d).is_none());
    }
}
