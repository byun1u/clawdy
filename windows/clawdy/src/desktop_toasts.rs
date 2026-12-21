//! Claude Desktop chat notifications, read from the Windows notification store
//! (docs/PROTOCOL.md §6). Read-only, through the system `winsqlite3.dll` (no bundled SQLite).

use std::ffi::{CString, c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::sessions::Event;
use crate::taskbar::wide;

const POLL: Duration = Duration::from_secs(3);
/// Pause before reopening the notification database after repeated failures.
const REOPEN: Duration = Duration::from_secs(30);
const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_OPEN_READONLY: c_int = 0x1;
const TITLE_MAX: usize = 60;
const QUERY: &str = "SELECT n.ArrivalTime, n.Payload FROM Notification n \
    JOIN NotificationHandler h ON n.HandlerId = h.RecordId \
    WHERE (h.PrimaryId LIKE 'Claude\\_%!Claude' ESCAPE '\\' \
        OR h.PrimaryId LIKE 'com.squirrel.AnthropicClaude.%') AND n.ArrivalTime > ?1 \
    ORDER BY n.ArrivalTime";
const LATEST: &str = "SELECT COALESCE(MAX(n.ArrivalTime), 0) FROM Notification n \
    JOIN NotificationHandler h ON n.HandlerId = h.RecordId \
    WHERE h.PrimaryId LIKE 'Claude\\_%!Claude' ESCAPE '\\' \
        OR h.PrimaryId LIKE 'com.squirrel.AnthropicClaude.%'";

type Db = *mut c_void;
type Stmt = *mut c_void;

/// The few SQLite entry points we need, resolved from winsqlite3.dll at run time.
struct Sqlite {
    open: unsafe extern "system" fn(*const c_char, *mut Db, c_int, *const c_char) -> c_int,
    prepare:
        unsafe extern "system" fn(Db, *const c_char, c_int, *mut Stmt, *mut *const c_char) -> c_int,
    bind_i64: unsafe extern "system" fn(Stmt, c_int, i64) -> c_int,
    step: unsafe extern "system" fn(Stmt) -> c_int,
    column_i64: unsafe extern "system" fn(Stmt, c_int) -> i64,
    column_blob: unsafe extern "system" fn(Stmt, c_int) -> *const c_void,
    column_bytes: unsafe extern "system" fn(Stmt, c_int) -> c_int,
    finalize: unsafe extern "system" fn(Stmt) -> c_int,
    busy_timeout: unsafe extern "system" fn(Db, c_int) -> c_int,
    close: unsafe extern "system" fn(Db) -> c_int,
}

impl Sqlite {
    #[allow(clippy::missing_transmute_annotations)] // sym!: the target is the field's type
    fn load() -> Option<Sqlite> {
        // only the system's copy (System32), never one found next to the app or elsewhere
        let name = wide("winsqlite3.dll");
        let lib =
            unsafe { LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if lib.is_null() {
            return None;
        }
        // Each symbol is transmuted to the type of the field it fills (the struct above).
        macro_rules! sym {
            ($name:literal) => {{
                let f = unsafe { GetProcAddress(lib, concat!($name, "\0").as_ptr()) }?;
                unsafe { std::mem::transmute::<_, _>(f) }
            }};
        }
        Some(Sqlite {
            open: sym!("sqlite3_open_v2"),
            prepare: sym!("sqlite3_prepare_v2"),
            bind_i64: sym!("sqlite3_bind_int64"),
            step: sym!("sqlite3_step"),
            column_i64: sym!("sqlite3_column_int64"),
            column_blob: sym!("sqlite3_column_blob"),
            column_bytes: sym!("sqlite3_column_bytes"),
            finalize: sym!("sqlite3_finalize"),
            busy_timeout: sym!("sqlite3_busy_timeout"),
            close: sym!("sqlite3_close"),
        })
    }
}

struct Store {
    sql: Sqlite,
    db: Db,
    last_arrival: i64,
}

impl Drop for Store {
    fn drop(&mut self) {
        unsafe { (self.sql.close)(self.db) };
    }
}

impl Store {
    fn open() -> Option<Store> {
        let sql = Sqlite::load()?;
        let local = std::env::var("LOCALAPPDATA").ok()?;
        let path = CString::new(format!(
            "{local}\\Microsoft\\Windows\\Notifications\\wpndatabase.db"
        ))
        .ok()?;
        let mut db: Db = null_mut();
        if unsafe { (sql.open)(path.as_ptr(), &mut db, SQLITE_OPEN_READONLY, null()) } != SQLITE_OK
        {
            if !db.is_null() {
                unsafe { (sql.close)(db) };
            }
            return None;
        }
        unsafe { (sql.busy_timeout)(db, 200) };
        let mut store = Store {
            sql,
            db,
            last_arrival: 0,
        };
        // Start from "now": toasts that arrived before Clawdy started are not new.
        store.last_arrival = store
            .query(LATEST, None, |s, stmt| unsafe { (s.column_i64)(stmt, 0) })?
            .pop()?;
        Some(store)
    }

    fn query<T>(
        &self,
        sql: &str,
        arg: Option<i64>,
        mut row: impl FnMut(&Sqlite, Stmt) -> T,
    ) -> Option<Vec<T>> {
        let text = CString::new(sql).ok()?;
        let mut stmt: Stmt = null_mut();
        if unsafe { (self.sql.prepare)(self.db, text.as_ptr(), -1, &mut stmt, null_mut()) }
            != SQLITE_OK
        {
            return None;
        }
        if let Some(a) = arg {
            unsafe { (self.sql.bind_i64)(stmt, 1, a) };
        }
        let mut out = Vec::new();
        let mut rc = unsafe { (self.sql.step)(stmt) };
        while rc == SQLITE_ROW {
            out.push(row(&self.sql, stmt));
            rc = unsafe { (self.sql.step)(stmt) };
        }
        unsafe { (self.sql.finalize)(stmt) };
        // anything but "done" (the database busy midway): no partial result, try again later
        (rc == SQLITE_DONE).then_some(out)
    }

    /// New Claude toasts since the last call: (arrival FILETIME, payload XML).
    fn poll(&mut self) -> Option<Vec<(i64, String)>> {
        let rows = self.query(QUERY, Some(self.last_arrival), |s, stmt| unsafe {
            let arrival = (s.column_i64)(stmt, 0);
            let ptr = (s.column_blob)(stmt, 1) as *const u8;
            let len = (s.column_bytes)(stmt, 1).max(0) as usize;
            let payload = if ptr.is_null() {
                String::new()
            } else {
                String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned()
            };
            (arrival, payload)
        })?;
        if let Some((arrival, _)) = rows.last() {
            self.last_arrival = *arrival;
        }
        Some(rows)
    }
}

/// FILETIME (100 ns since 1601) → Unix milliseconds.
pub fn filetime_to_unix_ms(ft: i64) -> u64 {
    (ft / 10_000 - 11_644_473_600_000).max(0) as u64
}

/// The `<text>` elements of a toast, XML-unescaped.
pub fn toast_texts(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<text") {
        let after = &rest[start + 5..];
        let Some(gt) = after.find('>') else { break };
        if after[..gt].ends_with('/') {
            rest = &after[gt + 1..];
            continue; // <text/>
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find("</text>") else {
            break;
        };
        out.push(unescape(&body[..end]));
        rest = &body[end + 7..];
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Session title from a toast: its first line, unless that is just the app name.
pub fn toast_title(texts: &[String]) -> Option<String> {
    let first = texts.iter().find(|t| !t.trim().is_empty())?;
    let pick = if first.trim().eq_ignore_ascii_case("claude") {
        texts
            .iter()
            .skip(1)
            .find(|t| !t.trim().is_empty())
            .unwrap_or(first)
    } else {
        first
    };
    let mut title: String = pick.trim().chars().take(TITLE_MAX).collect();
    if pick.trim().chars().count() > TITLE_MAX {
        title.push('…');
    }
    Some(title)
}

/// Runs forever on its own thread; turns each new Claude toast into a `desktop-chat` "Stop" event.
pub fn watch(target: usize, msg: u32) {
    if Sqlite::load().is_none() {
        eprintln!("desktop toasts: no winsqlite3.dll, chat tracking off");
        return;
    }
    // the database can be busy or not there yet (the app starts with Windows): ask again
    let mut waited = false;
    let mut store = loop {
        if let Some(store) = Store::open() {
            break store;
        }
        if !waited {
            eprintln!("desktop toasts: notification store not ready, trying again");
            waited = true;
        }
        std::thread::sleep(REOPEN);
    };
    eprintln!("desktop toasts: watching");
    let mut failures = 0;
    loop {
        std::thread::sleep(POLL);
        let Some(rows) = store.poll() else {
            // Windows may hold the database lock for a moment (SQLITE_BUSY): retry, and after
            // several failures in a row reopen the database instead of giving up.
            failures += 1;
            if failures >= 5 {
                eprintln!("desktop toasts: query keeps failing, reopening");
                drop(store);
                loop {
                    std::thread::sleep(REOPEN);
                    if let Some(s) = Store::open() {
                        store = s;
                        break;
                    }
                }
                failures = 0;
            }
            continue;
        };
        failures = 0;
        for (arrival, payload) in rows {
            let Some(title) = toast_title(&toast_texts(&payload)) else {
                continue;
            };
            let event = Event {
                event: "Stop".into(),
                session_id: format!("desktop-chat:{title}"),
                cwd: Some(title),
                notification_type: None,
                agent: None,
                tool: None,
                host: "desktop-chat".into(),
                claude_pid: None,
                transcript: None,
                term: Default::default(),
                ts: filetime_to_unix_ms(arrival),
            };
            let boxed = Box::into_raw(Box::new(event));
            if unsafe { PostMessageW(target as HWND, msg, 0, boxed as LPARAM) } == 0 {
                // a full queue loses this one toast; watching goes on
                drop(unsafe { Box::from_raw(boxed) });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_toast_texts_and_title() {
        let xml = r#"<toast><header id="x" title="Claude" arguments=""/><visual><binding template="ToastGeneric"><text>Claude</text><text>Trip plan &amp; budget is ready</text></binding></visual></toast>"#;
        let texts = toast_texts(xml);
        assert_eq!(texts, vec!["Claude", "Trip plan & budget is ready"]);
        assert_eq!(
            toast_title(&texts).as_deref(),
            Some("Trip plan & budget is ready")
        );
        let own = vec!["План поїздки".to_string(), "Відповідь готова".to_string()];
        assert_eq!(toast_title(&own).as_deref(), Some("План поїздки"));
        assert_eq!(toast_title(&[]), None);
    }

    #[test]
    fn filetime_conversion() {
        // 1970-01-01 00:00:00.123 UTC
        assert_eq!(
            filetime_to_unix_ms(116_444_736_000_000_000 + 1_230_000),
            123
        );
    }
}
