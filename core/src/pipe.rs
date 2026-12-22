//! The name of the Windows app's pipe (PROTOCOL §3): the app and its hook helper must make the
//! same one.

/// `\\.\pipe\clawdy-<user>` for the Windows user this process runs as.
pub fn pipe_name() -> String {
    format!(
        r"\\.\pipe\clawdy-{}",
        pipe_user(&std::env::var("USERNAME").unwrap_or_default())
    )
}

/// The username part of the pipe name (PROTOCOL §3): its ASCII letters, digits, `-` and `_`,
/// plus a hash of the whole name when anything else was dropped, so users whose names are not
/// ASCII (Cyrillic, say) never share one pipe.
fn pipe_user(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if kept.chars().count() == name.chars().count() {
        return kept;
    }
    let mut hash: u32 = 0x811C_9DC5; // FNV-1a over the UTF-16 units
    for unit in name.encode_utf16() {
        for byte in unit.to_le_bytes() {
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
    }
    format!("{kept}-{hash:08x}")
}

#[cfg(test)]
mod tests {
    use super::pipe_user;

    #[test]
    fn ascii_names_stay_as_they_are() {
        assert_eq!(pipe_user("rovch"), "rovch");
        assert_eq!(pipe_user("John_Doe-2"), "John_Doe-2");
    }

    #[test]
    fn other_names_get_a_hash_so_they_never_collide() {
        let a = pipe_user("Руслан");
        let b = pipe_user("Олена");
        assert!(a.starts_with('-') && a.len() == 9, "{a}");
        assert_ne!(a, b);
        assert_eq!(a, pipe_user("Руслан")); // the hook computes the same name
        let mixed = pipe_user("Jan Kowalski");
        assert!(mixed.starts_with("JanKowalski-"), "{mixed}");
    }
}
