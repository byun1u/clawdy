//! Claude Code hook helper (docs/PROTOCOL.md §2–3), macOS.
//!
//! Step 1: a stub that reads the event and exits. Forwarding over the Unix socket comes in
//! docs/macos.md step 8. Rules: never print anything, always exit 0, finish in < 20 ms.

use std::io::Read;

const MAX_STDIN: u64 = 1 << 20;

fn main() {
    let mut input = Vec::new();
    let _ = std::io::stdin().take(MAX_STDIN).read_to_end(&mut input);
}
