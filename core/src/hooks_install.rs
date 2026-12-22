//! Merges Clawdy's hooks into `~/.claude/settings.json` (docs/PROTOCOL.md §1).
//! Never overwrites the user's own hooks; ours are recognised by `clawdy-hook` in the command.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

pub const MARKER: &str = "clawdy-hook";

/// Event name and tool matcher (only tool events take one).
pub const EVENTS: &[(&str, Option<&str>)] = &[
    ("SessionStart", None),
    ("SessionEnd", None),
    ("UserPromptSubmit", None),
    ("PreToolUse", Some("*")),
    ("PostToolUse", Some("*")),
    ("PostToolUseFailure", Some("*")),
    ("PermissionRequest", Some("*")),
    ("Notification", None),
    ("SubagentStart", None),
    ("SubagentStop", None),
    ("PreCompact", None),
    ("PostCompact", None),
    ("Stop", None),
    ("StopFailure", None),
];

#[derive(Debug)]
pub enum InstallError {
    /// `~/.claude` does not exist: Claude Code is not installed (yet).
    ClaudeNotFound,
    /// settings.json is not valid JSON, or not a settings object we can merge into: left untouched.
    InvalidJson,
    Io(std::io::Error),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::ClaudeNotFound => f.write_str("Claude Code folder (~/.claude) not found"),
            InstallError::InvalidJson => {
                f.write_str("settings.json is not valid JSON or not a Claude Code settings object; left untouched")
            }
            InstallError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl From<std::io::Error> for InstallError {
    fn from(e: std::io::Error) -> Self {
        InstallError::Io(e)
    }
}

fn default_settings_path() -> Option<PathBuf> {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(home).map(|home| Path::new(&home).join(".claude").join("settings.json"))
}

/// Every Claude Code settings file to keep our hooks in: `~/.claude/settings.json` and, when
/// the user moved Claude's folder, `$CLAUDE_CONFIG_DIR/settings.json` (`config_dir`: the
/// variable as the app could read it).
pub fn settings_paths(config_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = config_dir
        .filter(|d| !d.as_os_str().is_empty())
        .map(|d| d.join("settings.json"))
        .into_iter()
        .collect();
    if let Some(d) = default_settings_path()
        && !out.contains(&d)
    {
        out.push(d);
    }
    out
}

/// The helper paths in our hooks in `settings` (a moved app leaves old ones behind).
fn our_helpers(settings: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for groups in settings
        .get("hooks")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|h| h.values())
        .filter_map(Value::as_array)
    {
        for h in groups
            .iter()
            .filter_map(|g| g.get("hooks").and_then(Value::as_array))
            .flatten()
            .filter(|h| is_ours(h))
        {
            if let Some(c) = h.get("command").and_then(Value::as_str)
                && !out.iter().any(|o| o == c)
            {
                out.push(c.to_owned());
            }
        }
    }
    out
}

/// A hook command (`hook_command`, in either form) back to the helper's path.
fn command_path(command: &str) -> PathBuf {
    let c = command.trim();
    // the guarded form: `[ -x "<path>" ] && "<path>" || true`
    let quoted = match c.strip_prefix(GUARD) {
        Some(rest) => rest.find("\" ]").map_or(rest, |end| &rest[..=end]),
        None => c,
    };
    PathBuf::from(
        quoted
            .trim()
            .trim_matches('"')
            .replace("\\$", "$")
            .replace("\\`", "`"),
    )
}

/// How the guarded form of the hook command begins (`guarded`).
const GUARD: &str = "[ -x ";

/// Keeps our hooks in one settings file pointing at `helper` (PROTOCOL §1): adds them when there
/// are none; points them at `helper` when they point at a helper that no longer exists (the app
/// was moved or deleted); leaves hooks of another copy whose helper still exists (a development
/// build, a second install). Nothing when Claude's folder is missing. Returns whether it wrote.
pub fn ensure_file(path: &Path, helper: &Path) -> Result<bool, InstallError> {
    let command = hook_command(helper);
    // A file that cannot be read or understood now is not "a file without our hooks": it is
    // left alone here, as `apply_to_file` leaves it (another program may be writing it), and
    // looked at again at the next pass. Read as empty, a file that became readable between
    // the two reads had its hooks pointed here though another copy's helper exists.
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let settings: Value = if json_text(&text).is_empty() {
        Value::Null
    } else {
        serde_json::from_str(json_text(&text)).map_err(|_| InstallError::InvalidJson)?
    };
    let ours = our_helpers(&settings);
    let mine = command_path(&command);
    // another copy whose helper still exists keeps its hooks
    if ours
        .iter()
        .any(|c| command_path(c) != mine && command_path(c).is_file())
    {
        return Ok(false);
    }
    // ours, as this version writes them (the same command for every event): nothing to do. An
    // older version's are written again: it knew fewer events, or wrote the command another way.
    if ours == [command.clone()] && complete(&settings, &command) {
        return Ok(false);
    }
    apply_to_file(path, Some(&command))
}

/// Every event in `EVENTS` has a hook with `command`.
fn complete(settings: &Value, command: &str) -> bool {
    EVENTS.iter().all(|(event, _)| {
        settings
            .get("hooks")
            .and_then(|h| h.get(*event))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|g| g.get("hooks").and_then(Value::as_array))
            .flatten()
            .any(|h| h.get("command").and_then(Value::as_str) == Some(command))
    })
}

/// The hook command for `helper`. On Windows the helper's path in quotes (`quoted`): the
/// uninstaller removes the hooks with the app. Elsewhere guarded (`guarded`): an app is deleted
/// by moving it to the Trash, nothing runs then, and the hooks it leaves must not fail.
pub fn hook_command(helper: &Path) -> String {
    if cfg!(windows) {
        quoted(helper)
    } else {
        guarded(helper)
    }
}

/// The helper's path: forward slashes, in double quotes, with `$` and the backtick escaped
/// (Claude Code runs hooks through a POSIX shell on Windows too).
fn quoted(helper: &Path) -> String {
    let path = helper
        .to_string_lossy()
        .replace('\\', "/")
        .replace('$', "\\$")
        .replace('`', "\\`");
    format!("\"{path}\"")
}

/// Runs the helper only when it is there: `[ -x "<path>" ] && "<path>" || true`. With the app
/// gone the hook does nothing and succeeds, instead of "command not found" on every event of
/// every Claude Code session.
fn guarded(helper: &Path) -> String {
    let q = quoted(helper);
    format!("{GUARD}{q} ] && {q} || true")
}

pub(crate) fn is_ours(hook: &Value) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains(MARKER))
}

/// Removes every Clawdy hook; drops groups/events/the `hooks` key only if we emptied them.
fn uninstall(settings: &mut Value) -> bool {
    let (changed, emptied) = remove_ours(settings);
    drop_emptied(settings, &emptied);
    if changed
        && let Some(root) = settings.as_object_mut()
        && root
            .get("hooks")
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty)
    {
        // not `remove`: that puts the last key into the gap (PROTOCOL §1: the order stays)
        root.shift_remove("hooks");
    }
    changed
}

/// Drops the events that only we had, if they are still empty.
fn drop_emptied(settings: &mut Value, emptied: &[String]) {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return;
    };
    for event in emptied {
        if hooks
            .get(event)
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            hooks.shift_remove(event);
        }
    }
}

/// Removes every Clawdy hook and the groups we emptied. Returns whether there was one, and the
/// events left with an empty list.
fn remove_ours(settings: &mut Value) -> (bool, Vec<String>) {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return (false, Vec::new());
    };
    let mut changed = false;
    let mut emptied = Vec::new();
    for (event, groups) in hooks.iter_mut() {
        let Some(groups) = groups.as_array_mut() else {
            continue;
        };
        let mut removed_here = false;
        groups.retain_mut(|group| {
            let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let n = list.len();
            list.retain(|h| !is_ours(h));
            if list.len() != n {
                removed_here = true;
                return !list.is_empty();
            }
            true
        });
        if removed_here {
            changed = true;
            if groups.is_empty() {
                emptied.push(event.clone());
            }
        }
    }
    (changed, emptied)
}

/// Replaces Clawdy's hooks with a fresh set pointing at `command`; the keys keep their order.
fn install(settings: &mut Value, command: &str) {
    let (_, emptied) = remove_ours(settings);
    if !settings.is_object() {
        *settings = Value::Object(Map::new());
    }
    let root = settings.as_object_mut().expect("object");
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()));
    if !hooks.is_object() {
        *hooks = Value::Object(Map::new());
    }
    let hooks = hooks.as_object_mut().expect("object");
    for (event, matcher) in EVENTS {
        let entry = json!({ "type": "command", "command": command, "async": true, "timeout": 5 });
        let group = match matcher {
            Some(m) => json!({ "matcher": m, "hooks": [entry] }),
            None => json!({ "hooks": [entry] }),
        };
        let list = hooks
            .entry(*event)
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(list) = list.as_array_mut() {
            list.push(group);
        }
    }
    // an event an older version hooked and this one does not
    drop_emptied(settings, &emptied);
}

/// A settings file we can merge into: an object whose `hooks`, if present, is an object of arrays.
fn shape_ok(settings: &Value) -> bool {
    let Some(root) = settings.as_object() else {
        return false;
    };
    match root.get("hooks") {
        None => true,
        Some(Value::Object(hooks)) => hooks.values().all(Value::is_array),
        Some(_) => false,
    }
}

/// Install (`Some(command)`) or uninstall (`None`) in every settings file the app keeps hooks
/// in (`settings_paths`): what `--install-hooks` and `--uninstall-hooks` do without a
/// `--settings` path. An uninstall that looked only at `~/.claude` left the hooks of a moved
/// Claude folder behind, pointing at a helper that is gone. Returns each file with its result.
pub fn apply_everywhere(
    config_dir: Option<&Path>,
    command: Option<&str>,
) -> Vec<(PathBuf, Result<bool, InstallError>)> {
    settings_paths(config_dir)
        .into_iter()
        .map(|path| {
            let result = apply_to_file(&path, command);
            (path, result)
        })
        .collect()
}

/// The exit code for `apply_everywhere`'s results: 0 when a file was handled and none failed
/// for a reason other than its folder not being there (the default folder is missing when
/// Claude's folder was moved); else 1.
pub fn exit_code(results: &[(PathBuf, Result<bool, InstallError>)]) -> i32 {
    let ok = results.iter().any(|r| r.1.is_ok());
    let failed = results
        .iter()
        .any(|r| matches!(r.1, Err(InstallError::InvalidJson | InstallError::Io(_))));
    i32::from(!ok || failed)
}

/// File-level install (`Some(command)`) or uninstall (`None`):
/// backup once, refuse invalid JSON, atomic write. Returns whether the file changed.
pub fn apply_to_file(path: &Path, command: Option<&str>) -> Result<bool, InstallError> {
    let dir = path.parent().ok_or(InstallError::ClaudeNotFound)?;
    if !dir.is_dir() {
        return Err(InstallError::ClaudeNotFound);
    }
    let original = match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let mut settings: Value = match &original {
        Some(text) if !json_text(text).is_empty() => {
            serde_json::from_str(json_text(text)).map_err(|_| InstallError::InvalidJson)?
        }
        _ => Value::Object(Map::new()),
    };
    if !shape_ok(&settings) {
        // valid JSON, but not the shape Claude Code uses: never replace the user's data
        return Err(InstallError::InvalidJson);
    }

    let changed = match command {
        Some(cmd) => {
            install(&mut settings, cmd);
            true
        }
        None => uninstall(&mut settings),
    };
    if !changed {
        return Ok(false);
    }

    if let Some(text) = &original {
        let backup = path.with_extension("json.clawdy-bak");
        if !backup.exists() {
            // create_new: never overwrite a backup made in the meantime; no backup, no change
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&backup)
            {
                Ok(mut f) => {
                    // a copy of a file its owner alone may read is not for others either
                    private_like(&f, path)?;
                    std::io::Write::write_all(&mut f, text.as_bytes())?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    let mut out = serde_json::to_string_pretty(&settings).map_err(|_| InstallError::InvalidJson)?;
    out.push('\n');
    // A symlinked settings.json (dotfiles sync) keeps its link: write to the file it points to.
    let is_link = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let target = if is_link {
        std::fs::canonicalize(path)?
    } else {
        path.to_path_buf()
    };
    // a name of this process's own: the app and the installer may write at the same moment,
    // and one must not rename the other's half-written file into place
    let tmp = target.with_extension(format!("json.clawdy-tmp-{}", std::process::id()));
    let written =
        write_like(&tmp, out.as_bytes(), &target).and_then(|()| std::fs::rename(&tmp, &target));
    if written.is_err() {
        // the file is held by another program just now: leave nothing behind, try again later
        let _ = std::fs::remove_file(&tmp);
    }
    written?;
    Ok(true)
}

/// Writes `text` to the new file `tmp`, all of it on the disk before it takes the place of
/// `like`, and with that file's access rights: a settings file its owner alone may read (it can
/// hold tokens) stays so.
fn write_like(tmp: &Path, text: &[u8], like: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create(tmp)?;
    private_like(&file, like)?;
    file.write_all(text)?;
    file.sync_all()
}

/// Gives the new, still empty `file` the access rights of `like` (the settings file it is
/// written for, or a copy of). Nothing when `like` is not there.
fn private_like(file: &std::fs::File, like: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    if let Ok(meta) = std::fs::metadata(like) {
        file.set_permissions(meta.permissions())?;
    }
    #[cfg(not(unix))]
    let _ = (file, like); // Windows: a new file takes the folder's access rights, as the old one did
    Ok(())
}

/// The JSON in a settings file's text: without the byte order mark some Windows editors put
/// first (Notepad, PowerShell 5's `Set-Content -Encoding UTF8`), which is not JSON, and without
/// the white space around it. A file written back has no mark.
fn json_text(text: &str) -> &str {
    text.trim_start_matches('\u{feff}').trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CMD: &str = "\"C:/Programs/Clawdy/clawdy-hook.exe\"";

    fn user_settings() -> Value {
        json!({
            "model": "opus",
            "hooks": {
                "Stop": [ { "hooks": [ { "type": "command", "command": "notify.exe" } ] } ],
                "PreToolUse": [ { "matcher": "Bash", "hooks": [ { "type": "command", "command": "guard.exe" } ] } ]
            }
        })
    }

    fn count_ours(v: &Value) -> usize {
        v["hooks"]
            .as_object()
            .map(|h| {
                h.values()
                    .flat_map(|g| g.as_array().into_iter().flatten())
                    .flat_map(|g| g["hooks"].as_array().into_iter().flatten())
                    .filter(|h| is_ours(h))
                    .count()
            })
            .unwrap_or(0)
    }

    #[test]
    fn refuses_settings_of_another_shape() {
        let dir = std::env::temp_dir().join(format!("clawdy-shape-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for text in ["[1, 2]", r#"{"hooks": 5}"#, r#"{"hooks": {"Stop": {}}}"#] {
            let path = dir.join("settings.json");
            std::fs::write(&path, text).unwrap();
            assert!(
                matches!(
                    apply_to_file(&path, Some("clawdy-hook.exe")),
                    Err(InstallError::InvalidJson)
                ),
                "{text}"
            );
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                text,
                "file must stay untouched"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn install_keeps_user_hooks_and_is_idempotent() {
        let mut s = user_settings();
        install(&mut s, CMD);
        install(&mut s, CMD);
        assert_eq!(count_ours(&s), EVENTS.len());
        assert_eq!(s["model"], "opus");
        assert_eq!(s["hooks"]["Stop"][0]["hooks"][0]["command"], "notify.exe");
        assert_eq!(s["hooks"]["PreToolUse"][0]["matcher"], "Bash");
        assert_eq!(s["hooks"]["PreToolUse"][1]["matcher"], "*");
        assert_eq!(s["hooks"]["Stop"][1]["hooks"][0]["async"], true);
    }

    #[test]
    fn uninstall_restores_the_original() {
        let mut s = user_settings();
        install(&mut s, CMD);
        assert!(uninstall(&mut s));
        assert_eq!(s, user_settings());
    }

    #[test]
    fn uninstall_from_empty_removes_hooks_key() {
        let mut s = json!({});
        install(&mut s, CMD);
        uninstall(&mut s);
        assert_eq!(s, json!({}));
    }

    #[test]
    fn invalid_json_is_left_untouched() {
        let dir = std::env::temp_dir().join(format!("clawdy-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, "{ not json").unwrap();
        assert!(matches!(
            apply_to_file(&file, Some(CMD)),
            Err(InstallError::InvalidJson)
        ));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ not json");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_private_settings_file_stays_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("clawdy-mode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        std::fs::write(&file, user_settings().to_string()).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(matches!(apply_to_file(&file, Some(CMD)), Ok(true)));
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o600,
            "the file its owner alone could read is open to others"
        );
        let backup = dir.join("settings.json.clawdy-bak");
        let mode = std::fs::metadata(&backup).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "its backup is open to others");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_byte_order_mark_is_not_invalid_json() {
        let dir = std::env::temp_dir().join(format!("clawdy-bom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        let original = format!("\u{feff}{}\r\n", user_settings());
        std::fs::write(&file, &original).unwrap();
        let helper = dir.join("clawdy-hook.exe");
        // kept by the app, as any file: our hooks added, the user's own left
        assert!(matches!(ensure_file(&file, &helper), Ok(true)));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.starts_with('\u{feff}'), "written back with the mark");
        let written: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(count_ours(&written), EVENTS.len());
        assert_eq!(written["model"], "opus");
        assert!(matches!(ensure_file(&file, &helper), Ok(false)));
        // the backup is the file as it was, mark and all; nothing else is left beside it
        let backup = std::fs::read_to_string(dir.join("settings.json.clawdy-bak")).unwrap();
        assert_eq!(backup, original);
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["settings.json", "settings.json.clawdy-bak"]);
        // and the uninstaller takes ours out of a file that still has the mark
        std::fs::write(&file, format!("\u{feff}{text}")).unwrap();
        assert!(matches!(apply_to_file(&file, None), Ok(true)));
        let left: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(left, user_settings());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_claude_dir_is_reported() {
        let file = std::env::temp_dir()
            .join("clawdy-no-such-dir-xyz")
            .join("settings.json");
        assert!(matches!(
            apply_to_file(&file, Some(CMD)),
            Err(InstallError::ClaudeNotFound)
        ));
    }

    #[test]
    fn the_hook_command_is_quoted_for_a_posix_shell() {
        assert_eq!(
            quoted(Path::new(
                r"C:\Users\me\AppData\Local\Programs\Clawdy\clawdy-hook.exe"
            )),
            r#""C:/Users/me/AppData/Local/Programs/Clawdy/clawdy-hook.exe""#
        );
        assert_eq!(
            quoted(Path::new(r"C:\Users\a$b`c\clawdy-hook.exe")),
            r#""C:/Users/a\$b\`c/clawdy-hook.exe""#
        );
    }

    #[test]
    fn the_guarded_command_does_nothing_when_the_helper_is_gone() {
        let helper = Path::new("/Applications/My Apps/Clawdy.app/Contents/MacOS/clawdy-hook");
        let cmd = guarded(helper);
        assert_eq!(
            cmd,
            r#"[ -x "/Applications/My Apps/Clawdy.app/Contents/MacOS/clawdy-hook" ] && "/Applications/My Apps/Clawdy.app/Contents/MacOS/clawdy-hook" || true"#
        );
        // ours by the marker, and both forms give the helper's path back
        assert!(is_ours(&json!({ "command": cmd })));
        assert_eq!(command_path(&cmd), helper);
        assert_eq!(command_path(&quoted(helper)), helper);
        let odd = Path::new("/Users/a$b`c/Clawdy.app/Contents/MacOS/clawdy-hook");
        assert_eq!(command_path(&guarded(odd)), odd);
        // as a shell runs it: success and no output with the helper missing; the helper runs
        // when it is there
        #[cfg(unix)]
        {
            let dir = std::env::temp_dir().join(format!("clawdy guard {}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let helper = dir.join("clawdy-hook");
            let run = |cmd: &str| {
                std::process::Command::new("/bin/sh")
                    .args(["-c", cmd])
                    .output()
                    .unwrap()
            };
            let gone = run(&guarded(&helper));
            assert!(gone.status.success());
            assert!(gone.stdout.is_empty() && gone.stderr.is_empty());
            std::fs::write(&helper, "#!/bin/sh\necho ran\n").unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
            let there = run(&guarded(&helper));
            assert!(there.status.success());
            assert_eq!(String::from_utf8_lossy(&there.stdout), "ran\n");
            // a helper that fails does not make the hook fail either
            std::fs::write(&helper, "#!/bin/sh\nexit 3\n").unwrap();
            assert!(run(&guarded(&helper)).status.success());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn hooks_of_an_older_version_are_written_again() {
        let dir = std::env::temp_dir().join(format!("clawdy-upgrade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.json");
        let helper = dir.join("clawdy-hook");
        std::fs::write(&helper, "").unwrap();
        let read = || -> Value {
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap()
        };
        // an older version: the plain quoted command, and no PostCompact hook yet
        let mut old = json!({ "model": "x" });
        install(&mut old, &quoted(&helper));
        old["hooks"].as_object_mut().unwrap().remove("PostCompact");
        std::fs::write(&settings, old.to_string()).unwrap();
        assert!(ensure_file(&settings, &helper).unwrap());
        let now = read();
        let cmd = hook_command(&helper);
        assert!(complete(&now, &cmd));
        assert_eq!(our_helpers(&now), vec![cmd.clone()]);
        assert_eq!(now["model"], "x");
        // once written as this version writes them: left alone
        assert!(!ensure_file(&settings, &helper).unwrap());
        // one event's hook removed by hand: written again
        let mut cut = read();
        cut["hooks"].as_object_mut().unwrap().remove("Stop");
        std::fs::write(&settings, cut.to_string()).unwrap();
        assert!(ensure_file(&settings, &helper).unwrap());
        assert!(complete(&read(), &cmd));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_adds_keeps_and_repoints_our_hooks() {
        let dir = std::env::temp_dir().join(format!("clawdy-ensure-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.json");
        // two installed copies: the current one and another one that still exists
        let current = dir.join("current").join("clawdy-hook");
        let other = dir.join("other").join("clawdy-hook");
        for h in [&current, &other] {
            std::fs::create_dir_all(h.parent().unwrap()).unwrap();
            std::fs::write(h, "").unwrap();
        }
        // none yet: added
        assert!(ensure_file(&settings, &current).unwrap());
        assert!(!ensure_file(&settings, &current).unwrap());
        // another copy that exists keeps its hooks
        assert!(!ensure_file(&settings, &other).unwrap());
        // the copy the hooks point at was moved away: they follow the one running now
        std::fs::remove_file(&current).unwrap();
        assert!(ensure_file(&settings, &other).unwrap());
        // the command as written (forward slashes, in quotes, also on Windows)
        let text = std::fs::read_to_string(&settings).unwrap();
        let written = |h: &Path| serde_json::to_string(&hook_command(h)).unwrap();
        let written = |h: &Path| written(h).trim_matches('"').to_owned();
        assert!(text.contains(&written(&other)));
        assert!(!text.contains(&written(&current)));
        // Claude's folder missing: nothing
        assert!(ensure_file(&dir.join("nope").join("settings.json"), &other).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_leaves_a_file_it_cannot_understand() {
        let dir = std::env::temp_dir().join(format!("clawdy-ensure-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.json");
        let helper = dir.join("clawdy-hook");
        std::fs::write(&helper, "").unwrap();
        // half written by another program, or not JSON at all: untouched, no backup, an error
        for text in ["{ \"hooks\": {", "not json", "[1, 2]"] {
            std::fs::write(&settings, text).unwrap();
            assert!(ensure_file(&settings, &helper).is_err(), "{text}");
            assert_eq!(std::fs::read_to_string(&settings).unwrap(), text);
            assert!(!settings.with_extension("json.clawdy-bak").exists());
        }
        // an empty file is a settings file without anything in it
        std::fs::write(&settings, "\n").unwrap();
        assert!(ensure_file(&settings, &helper).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn install_and_uninstall_reach_every_settings_file() {
        let dir = std::env::temp_dir().join(format!("clawdy-everywhere-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // the moved Claude folder (the default one is the test machine's own: not written to)
        let moved = dir.join("settings.json");
        std::fs::write(&moved, "{\"model\": \"x\"}").unwrap();
        assert!(apply_to_file(&moved, Some(CMD)).unwrap());
        assert!(std::fs::read_to_string(&moved).unwrap().contains(MARKER));
        assert!(apply_to_file(&moved, None).unwrap());
        let text = std::fs::read_to_string(&moved).unwrap();
        assert!(!text.contains(MARKER) && text.contains("model"));
        // the exit code: a missing default folder does not fail a moved one that was handled
        let ok = |r| (PathBuf::from("a"), r);
        assert_eq!(
            exit_code(&[ok(Ok(true)), ok(Err(InstallError::ClaudeNotFound))]),
            0
        );
        assert_eq!(exit_code(&[ok(Ok(false))]), 0);
        assert_eq!(exit_code(&[ok(Err(InstallError::ClaudeNotFound))]), 1);
        assert_eq!(
            exit_code(&[ok(Ok(true)), ok(Err(InstallError::InvalidJson))]),
            1
        );
        assert_eq!(exit_code(&[]), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_moved_claude_folder_is_one_more_settings_file() {
        let custom = Path::new("/Users/me/cfg/claude");
        let paths = settings_paths(Some(custom));
        assert_eq!(paths[0], custom.join("settings.json"));
        assert!(paths.len() <= 2);
        assert_eq!(settings_paths(None).len(), 1);
    }

    /// Hooks written again (the app moved, a new version) or removed: the user's keys and events
    /// stay in their order.
    #[test]
    fn keys_keep_their_order() {
        let keys = |v: &Value| -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() };
        let user = json!([{ "hooks": [{ "type": "command", "command": "mine" }] }]);
        let mut s = json!({ "model": "x", "hooks": { "Zed": user, "Alpha": user }, "theme": "y", "env": {} });
        let root = keys(&s);
        install(&mut s, "/a/clawdy-hook");
        s["hooks"]["Old"] =
            json!([{ "hooks": [{ "type": "command", "command": "/a/clawdy-hook" }] }]);
        let events = keys(&s["hooks"]);
        install(&mut s, "/b/clawdy-hook");
        assert_eq!(keys(&s), root);
        assert_eq!(keys(&s["hooks"]), events[..events.len() - 1]);
        uninstall(&mut s);
        assert_eq!(keys(&s), root);
        assert_eq!(keys(&s["hooks"]), ["Zed", "Alpha"]);
        // only ours: the key goes, the others stay in order
        let mut s = json!({ "a": 1, "hooks": {}, "b": 2, "c": 3 });
        install(&mut s, "/a/clawdy-hook");
        uninstall(&mut s);
        assert_eq!(keys(&s), ["a", "b", "c"]);
    }
}
