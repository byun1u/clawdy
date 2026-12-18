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

pub fn default_settings_path() -> Option<PathBuf> {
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

/// A hook command (`hook_command`) back to the helper's path.
fn command_path(command: &str) -> PathBuf {
    PathBuf::from(
        command
            .trim()
            .trim_matches('"')
            .replace("\\$", "$")
            .replace("\\`", "`"),
    )
}

/// Keeps our hooks in one settings file pointing at `helper` (PROTOCOL §1): adds them when there
/// are none; points them at `helper` when they point at a helper that no longer exists (the app
/// was moved or deleted); leaves hooks of another copy whose helper still exists (a development
/// build, a second install). Nothing when Claude's folder is missing. Returns whether it wrote.
pub fn ensure_file(path: &Path, helper: &Path) -> Result<bool, InstallError> {
    let command = hook_command(helper);
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let settings: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let ours = our_helpers(&settings);
    if ours.contains(&command) || ours.iter().any(|c| command_path(c).is_file()) {
        return Ok(false);
    }
    apply_to_file(path, Some(&command))
}

/// The helper's path as the hook command: forward slashes, in double quotes, with `$` and the
/// backtick escaped (Claude Code runs hooks through a POSIX shell on Windows too).
pub fn hook_command(helper: &Path) -> String {
    let path = helper
        .to_string_lossy()
        .replace('\\', "/")
        .replace('$', "\\$")
        .replace('`', "\\`");
    format!("\"{path}\"")
}

pub(crate) fn is_ours(hook: &Value) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains(MARKER))
}

/// Removes every Clawdy hook; drops groups/events/the `hooks` key only if we emptied them.
pub fn uninstall(settings: &mut Value) -> bool {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return false;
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
    for event in emptied {
        hooks.remove(&event);
    }
    if changed
        && hooks.is_empty()
        && let Some(root) = settings.as_object_mut()
    {
        root.remove("hooks");
    }
    changed
}

/// Replaces Clawdy's hooks with a fresh set pointing at `command`.
pub fn install(settings: &mut Value, command: &str) {
    uninstall(settings);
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
        Some(text) if !text.trim().is_empty() => {
            serde_json::from_str(text).map_err(|_| InstallError::InvalidJson)?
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
                Ok(mut f) => std::io::Write::write_all(&mut f, text.as_bytes())?,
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
    let tmp = target.with_extension("json.clawdy-tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(&tmp, &target)?;
    Ok(true)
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
            hook_command(Path::new(
                r"C:\Users\me\AppData\Local\Programs\Clawdy\clawdy-hook.exe"
            )),
            r#""C:/Users/me/AppData/Local/Programs/Clawdy/clawdy-hook.exe""#
        );
        assert_eq!(
            hook_command(Path::new(r"C:\Users\a$b`c\clawdy-hook.exe")),
            r#""C:/Users/a\$b\`c/clawdy-hook.exe""#
        );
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
    fn a_moved_claude_folder_is_one_more_settings_file() {
        let custom = Path::new("/Users/me/cfg/claude");
        let paths = settings_paths(Some(custom));
        assert_eq!(paths[0], custom.join("settings.json"));
        assert!(paths.len() <= 2);
        assert_eq!(settings_paths(None).len(), 1);
    }
}
