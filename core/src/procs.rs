//! Telling a Claude Code process from its executable's path and, for an old npm install that runs
//! under Node, its command line (PROTOCOL §2 `claude_pid`, §4). Also, on Windows, Claude Desktop's own executable
//! (by its path) and VS Code-like editors (by the file name). Shared by both apps and both hook
//! helpers.
//!
//! Claude Code runs as:
//! - the native installer's binary: `~/.local/share/claude/versions/2.1.352` (named by version)
//!   or `…/claude`; on macOS since 2.1.353 in a bundle of its own,
//!   `…/claude/versions/bundles/2.1.354@…/claude.app/Contents/MacOS/claude` (an app to macOS,
//!   so what looks for a session's terminal or for Claude Desktop must not stop at it);
//! - npm: the native binary copied or linked over the package's `bin/claude.exe` (also on macOS),
//!   or, followed through a link, `…/@anthropic-ai/claude-code-<platform>/claude`;
//! - Windows: `claude.exe`;
//! - old npm releases: `node …/@anthropic-ai/claude-code/cli.js`.
//!
//! Claude Desktop's own executable (`Claude.app/Contents/MacOS/Claude`) is not Claude Code: the
//! name is matched case-sensitively on macOS.

/// A Claude Code executable (`/` or `\` separators).
pub fn is_claude_code(path: &str) -> bool {
    let p = path.replace('\\', "/");
    let name = p.rsplit('/').next().unwrap_or("");
    name == "claude"
        || name.eq_ignore_ascii_case("claude.exe") && !is_claude_desktop_exe(&p)
        || p.contains("/claude/versions/")
        || p.contains("/@anthropic-ai/claude-code")
}

/// Node running Claude Code from npm (old releases): its command line names the package.
pub fn is_claude_code_node(path: &str, args: &str) -> bool {
    let name = path.replace('\\', "/");
    let name = name.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    (name == "node" || name == "node.exe")
        && (args.contains("@anthropic-ai/claude-code")
            || args.contains("@anthropic-ai\\claude-code"))
}

/// Claude Desktop's own executable on Windows: the Microsoft Store package
/// (`WindowsApps\\Claude_…\\claude.exe`) or the per-user install (`AnthropicClaude\\app-…`).
pub fn is_claude_desktop_exe(p: &str) -> bool {
    let l = p.replace('\\', "/").to_ascii_lowercase();
    l.contains("/windowsapps/claude_") || l.contains("/anthropicclaude/")
}

/// VS Code or an editor built on it (same extension, same terminal, same way to focus): by the
/// executable's file name on Windows.
pub fn is_vscode_like_exe(path: &str) -> bool {
    let n = path.replace('\\', "/");
    let n = n.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        n.as_str(),
        "code.exe" | "code - insiders.exe" | "cursor.exe" | "windsurf.exe" | "vscodium.exe"
    )
}

/// Windows: the `claude.exe` that Claude Desktop runs for its Code tab (it keeps its own copies in
/// `claude-code` and `claude-data` folders). The npm package has a `claude-code` folder too, in
/// `@anthropic-ai`: that one runs in a terminal.
pub fn is_claude_desktop_code(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    !path.contains("\\@anthropic-ai\\")
        && (path.contains("\\claude-data\\") || path.contains("\\claude-code\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_claude_code_is_installed() {
        assert!(is_claude_code(
            "/Users/me/.local/share/claude/versions/2.1.352"
        ));
        assert!(is_claude_code(
            "/Users/me/.local/share/claude/versions/bundles/2.1.354@b8af.fb97/claude.app/Contents/MacOS/claude"
        ));
        assert!(is_claude_code("/Users/me/.local/bin/claude"));
        assert!(is_claude_code(
            "/opt/homebrew/lib/node_modules/@anthropic-ai/claude-code/bin/claude.exe"
        ));
        assert!(is_claude_code(
            "/opt/homebrew/lib/node_modules/@anthropic-ai/claude-code-darwin-arm64/claude"
        ));
        assert!(is_claude_code(
            r"C:\Users\me\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe"
        ));
        assert!(is_claude_code(r"C:\Users\me\.local\bin\claude.exe"));
        assert!(is_claude_code_node(
            "/usr/local/bin/node",
            "node /usr/local/lib/node_modules/@anthropic-ai/claude-code/cli.js"
        ));
        assert!(!is_claude_code_node(
            "/usr/local/bin/node",
            "node server.js"
        ));
    }

    #[test]
    fn claude_desktop_itself_is_not_claude_code() {
        assert!(!is_claude_code(
            "/Applications/Claude.app/Contents/MacOS/Claude"
        ));
        assert!(!is_claude_code(
            r"C:\Program Files\WindowsApps\Claude_1.0.0_x64__abc\app\claude.exe"
        ));
        assert!(!is_claude_code("/usr/bin/zsh"));
        let desktop = r"C:\Users\me\AppData\Local\AnthropicClaude\app-1.2.3\claude.exe";
        assert!(!is_claude_code(desktop));
        assert!(is_claude_desktop_exe(desktop));
        assert!(is_vscode_like_exe(r"C:\Programs\cursor\Cursor.exe"));
        assert!(!is_vscode_like_exe("notepad.exe"));
    }

    #[test]
    fn claude_desktops_code_tab_is_not_the_npm_package() {
        assert!(is_claude_desktop_code(
            r"C:\Users\me\AppData\Local\Claude-Data\claude_pzs8sxrjxfjjc\claude-code\2.1.354\3c0bcad9fa80\claude.exe"
        ));
        assert!(!is_claude_desktop_code(
            r"C:\Users\me\AppData\Roaming\npm\node_modules\@anthropic-ai\claude-code\bin\claude.exe"
        ));
        assert!(!is_claude_desktop_code(
            r"C:\Users\me\.local\bin\claude.exe"
        ));
    }
}
