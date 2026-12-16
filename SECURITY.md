# Security

Please report a vulnerability privately: on GitHub, **Security → Report a vulnerability** in this
repository. Do not open a public issue for it. You will get an answer within a few days.

What Clawdy touches, so you know where to look:
- `~/.claude/settings.json`: the installer adds Clawdy's hooks (and removes them on uninstall),
  keeping everything else and writing a backup first.
- A named pipe `\\.\pipe\clawdy-<user>` on your machine, where the hook helper sends one line per
  Claude event.
- The network: only `api.github.com` (the update check) and GitHub's download of a new release.

Only the latest release gets fixes.
