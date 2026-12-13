//! ============================================================================
//! LUMENFORGE ENGINE — lf-db
//! Std-only SQLite persistence. Loads the system sqlite3.dll at runtime and
//! drives the C API through function pointers — zero external crates, and the
//! rest of the workspace never links SQLite directly.
//!
//! If no sqlite3.dll can be found, `Db::open` fails cleanly and callers fall
//! back to JSON files, so the game always boots.
//! ============================================================================

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use std::sync::OnceLock;

// ---------------------------------------------------------------------------
// SQLite C ABI (subset we use)
// ---------------------------------------------------------------------------
type SqliteDb = *mut c_void;
type SqlStmt = *mut c_void;

type FnLibversion = unsafe extern "C" fn() -> *const c_char;
type FnOpenV2 = unsafe extern "C" fn(*const c_char, *mut SqliteDb, c_int, *const c_char) -> c_int;
type FnCloseV2 = unsafe extern "C" fn(SqliteDb) -> c_int;
type FnExec = unsafe extern "C" fn(SqliteDb, *const c_char, *mut c_void, *mut c_void, *mut *mut c_char) -> c_int;
type FnPrepareV2 = unsafe extern "C" fn(SqliteDb, *const c_char, c_int, *mut SqlStmt, *mut *mut c_char) -> c_int;
type FnStep = unsafe extern "C" fn(SqlStmt) -> c_int;
type FnFinalize = unsafe extern "C" fn(SqlStmt) -> c_int;
type FnBindText = unsafe extern "C" fn(SqlStmt, c_int, *const c_char, c_int, *const c_void) -> c_int;
type FnBindInt64 = unsafe extern "C" fn(SqlStmt, c_int, i64) -> c_int;
type FnBindDouble = unsafe extern "C" fn(SqlStmt, c_int, f64) -> c_int;
type FnBindNull = unsafe extern "C" fn(SqlStmt, c_int) -> c_int;
type FnColumnCount = unsafe extern "C" fn(SqlStmt) -> c_int;
type FnColumnType = unsafe extern "C" fn(SqlStmt, c_int) -> c_int;
type FnColumnText = unsafe extern "C" fn(SqlStmt, c_int) -> *const u8;
type FnColumnInt64 = unsafe extern "C" fn(SqlStmt, c_int) -> i64;
type FnColumnDouble = unsafe extern "C" fn(SqlStmt, c_int) -> f64;
type FnErrmsg = unsafe extern "C" fn(SqliteDb) -> *const c_char;
type FnChanges = unsafe extern "C" fn(SqliteDb) -> c_int;

// return codes
const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_DONE: c_int = 101;
const SQLITE_OPEN_READWRITE: c_int = 0x00000002;
const SQLITE_OPEN_CREATE: c_int = 0x00000004;

const COL_TEXT: c_int = 3;
const COL_INT: c_int = 1;
const COL_NULL: c_int = 5;

pub struct Api {
    pub libversion: FnLibversion,
    pub open_v2: FnOpenV2,
    pub close_v2: FnCloseV2,
    pub exec: FnExec,
    pub prepare_v2: FnPrepareV2,
    pub step: FnStep,
    pub finalize: FnFinalize,
    pub bind_text: FnBindText,
    pub bind_int64: FnBindInt64,
    pub bind_double: FnBindDouble,
    pub bind_null: FnBindNull,
    pub column_count: FnColumnCount,
    pub column_type: FnColumnType,
    pub column_text: FnColumnText,
    pub column_int64: FnColumnInt64,
    pub column_double: FnColumnDouble,
    pub errmsg: FnErrmsg,
    pub changes: FnChanges,
}

struct Loaded {
    h: RawH,
    api: Api,
    path: String,
}

/// opaque handle; the library stays loaded for the process lifetime (static)
struct RawH(*mut c_void);
unsafe impl Send for RawH {}
unsafe impl Sync for RawH {}

static LOADED: OnceLock<Result<Loaded, String>> = OnceLock::new();

fn sym<T: Copy>(h: *mut c_void, name: &str) -> Option<T> {
    // CString is mandatory: raw &str literals are not reliably NUL-terminated
    // in this toolchain's rodata, and GetProcAddress reads a C string.
    let cs = CString::new(name).ok()?;
    #[cfg(target_os = "windows")]
    {
        extern "system" {
            fn GetProcAddress(hmod: *mut c_void, name: *const i8) -> *mut c_void;
        }
        let p = unsafe { GetProcAddress(h, cs.as_ptr()) };
        if p.is_null() {
            None
        } else {
            // SAFETY: all SQLite symbols have C ABI
            Some(unsafe { std::mem::transmute_copy(&p) })
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (h, name);
        None
    }
}

/// locate sqlite3.dll, resolve the C API, and smoke-test it. Windows only.
/// Candidates are ordered by known reliability: the Python-bundled DLLs load
/// fine but hard-crash on open (they assume Python's environment), so they
/// are deliberately NOT candidates — a hard crash at boot is worse than an
/// `Err` that lets the caller fall back to JSON files.
#[allow(clippy::missing_safety_doc)]
unsafe fn load_api() -> Result<Loaded, String> {
    #[cfg(target_os = "windows")]
    {
        extern "system" {
            fn LoadLibraryA(name: *const i8) -> *mut c_void;
        }
        let candidates: [&str; 5] = [
            "sqlite3.dll",
            "C:\\Windows\\System32\\sqlite3.dll",
            "C:\\Program Files\\HeidiSQL\\sqlite3.dll",
            "C:\\msys64\\usr\\bin\\sqlite3.dll",
            "C:\\msys64\\mingw64\\bin\\sqlite3.dll",
        ];
        let mut last_err = String::from("sqlite3.dll not found");
        for c in candidates.iter() {
            let cs = CString::new(*c).unwrap();
            let h = unsafe { LoadLibraryA(cs.as_ptr()) };
            if h.is_null() {
                continue;
            }
            match resolve_api(h, *c) {
                Ok(api) => {
                    let smoke = CString::new(":memory:").unwrap();
                    let mut db: *mut c_void = std::ptr::null_mut();
                    let rc = unsafe {
                        (api.open_v2)(
                            smoke.as_ptr(),
                            &mut db,
                            SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE,
                            std::ptr::null(),
                        )
                    };
                    let ok = rc == SQLITE_OK && !db.is_null();
                    if ok {
                        let sel = CString::new("SELECT 1").unwrap();
                        unsafe { (api.exec)(db, sel.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
                        let cerr = unsafe { (api.close_v2)(db) };
                        if cerr != SQLITE_OK {
                            continue; // broken build: try the next candidate
                        }
                    }
                    if !ok {
                        let msg = unsafe { CStr::from_ptr((api.errmsg)(if db.is_null() { std::ptr::null_mut() } else { db }) ) }
                            .to_string_lossy()
                            .into_owned();
                        last_err = format!("{}: open failed ({}, {})", c, rc, msg);
                        continue;
                    }
                    return Ok(Loaded { h: RawH(h), api, path: c.to_string() });
                }
                Err(e) => {
                    last_err = format!("{}: {}", c, e);
                }
            }
        }
        Err(format!(
            "no usable sqlite3.dll (searched system32, HeidiSQL, msys64). Last error: {}",
            last_err
        ))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("lf-db: sqlite3 dynamic load is implemented for Windows".into())
    }
}

fn resolve_api(h: *mut c_void, _c: &str) -> Result<Api, String> {
    Ok(Api {
        libversion: sym(h, "sqlite3_libversion").ok_or("missing sqlite3_libversion")?,
        open_v2: sym(h, "sqlite3_open_v2").ok_or("missing sqlite3_open_v2")?,
        close_v2: sym(h, "sqlite3_close_v2").ok_or("missing sqlite3_close_v2")?,
        exec: sym(h, "sqlite3_exec").ok_or("missing sqlite3_exec")?,
        prepare_v2: sym(h, "sqlite3_prepare_v2").ok_or("missing sqlite3_prepare_v2")?,
        step: sym(h, "sqlite3_step").ok_or("missing sqlite3_step")?,
        finalize: sym(h, "sqlite3_finalize").ok_or("missing sqlite3_finalize")?,
        bind_text: sym(h, "sqlite3_bind_text").ok_or("missing sqlite3_bind_text")?,
        bind_int64: sym(h, "sqlite3_bind_int64").ok_or("missing sqlite3_bind_int64")?,
        bind_double: sym(h, "sqlite3_bind_double").ok_or("missing sqlite3_bind_double")?,
        bind_null: sym(h, "sqlite3_bind_null").ok_or("missing sqlite3_bind_null")?,
        column_count: sym(h, "sqlite3_column_count").ok_or("missing sqlite3_column_count")?,
        column_type: sym(h, "sqlite3_column_type").ok_or("missing sqlite3_column_type")?,
        column_text: sym(h, "sqlite3_column_text").ok_or("missing sqlite3_column_text")?,
        column_int64: sym(h, "sqlite3_column_int64").ok_or("missing sqlite3_column_int64")?,
        column_double: sym(h, "sqlite3_column_double").ok_or("missing sqlite3_column_double")?,
        errmsg: sym(h, "sqlite3_errmsg").ok_or("missing sqlite3_errmsg")?,
        changes: sym(h, "sqlite3_changes").ok_or("missing sqlite3_changes")?,
    })
}

fn api() -> Result<&'static Loaded, String> {
    LOADED
        .get_or_init(|| unsafe { load_api() })
        .as_ref()
        .map_err(|e| e.clone())
}

/// which sqlite3.dll we can use, and its version (None = not available)
pub fn available() -> Option<(String, String)> {
    let l = api().ok()?;
    let ver = unsafe { CStr::from_ptr((l.api.libversion)()) }
        .to_string_lossy()
        .into_owned();
    Some((l.path.clone(), ver))
}

// ---------------------------------------------------------------------------
// Value / Row
// ---------------------------------------------------------------------------
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
}

impl Value {
    /// string form (numbers are rendered; Null → "")
    pub fn as_str(&self) -> String {
        match self {
            Value::Text(s) => s.clone(),
            Value::Int(i) => i.to_string(),
            Value::Real(r) => format!("{}", r),
            Value::Null => String::new(),
        }
    }
    pub fn as_i64(&self) -> i64 {
        match self {
            Value::Int(i) => *i,
            Value::Real(r) => *r as i64,
            Value::Text(s) => s.parse().unwrap_or(0),
            Value::Null => 0,
        }
    }
    pub fn as_f64(&self) -> f64 {
        match self {
            Value::Real(r) => *r,
            Value::Int(i) => *i as f64,
            Value::Text(s) => s.parse().unwrap_or(0.0),
            Value::Null => 0.0,
        }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }
}

#[derive(Clone, Debug)]
pub struct Row {
    pub cols: Vec<Value>,
}

impl Row {
    pub fn get(&self, i: usize) -> &Value {
        self.cols.get(i).unwrap_or(&Value::Null)
    }
}

// ---------------------------------------------------------------------------
// Db
// ---------------------------------------------------------------------------
/// read one result column from a stepped statement, with correct NULL handling
fn read_col(l: &Loaded, stmt: SqlStmt, i: c_int) -> Value {
    let t = unsafe { (l.api.column_type)(stmt, i) };
    if t == COL_NULL {
        Value::Null
    } else if t == COL_TEXT {
        let p = unsafe { (l.api.column_text)(stmt, i) };
        if p.is_null() {
            Value::Null
        } else {
            Value::Text(unsafe { CStr::from_ptr(p as *const c_char) }.to_string_lossy().into_owned())
        }
    } else if t == COL_INT {
        Value::Int(unsafe { (l.api.column_int64)(stmt, i) })
    } else {
        Value::Real(unsafe { (l.api.column_double)(stmt, i) })
    }
}

pub struct Db {
    h: SqliteDb,
    l: &'static Loaded,
}

impl Db {
    /// open (creating if needed) a database file
    pub fn open(path: &str) -> Result<Db, String> {
        let l = api()?;
        let cs = CString::new(path).map_err(|_| "bad path".to_string())?;
        let mut h: SqliteDb = std::ptr::null_mut();
        let rc = unsafe { (l.api.open_v2)(cs.as_ptr(), &mut h, SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE, std::ptr::null()) };
        if rc != SQLITE_OK || h.is_null() {
            let msg = unsafe { CStr::from_ptr((l.api.errmsg)(if h.is_null() { std::ptr::null_mut() } else { h }) ) }
                .to_string_lossy()
                .into_owned();
            return Err(format!("sqlite3_open_v2 failed ({}): {}", rc, msg));
        }
        // journal mode for durability without WAL files cluttering
        let _ = Self::exec_raw(l, h, "PRAGMA journal_mode=TRUNCATE;");
        let _ = Self::exec_raw(l, h, "PRAGMA synchronous=NORMAL;");
        Ok(Db { h, l })
    }

    fn exec_raw(l: &Loaded, h: SqliteDb, sql: &str) -> Result<(), String> {
        let cs = CString::new(sql).unwrap();
        let rc = unsafe { (l.api.exec)(h, cs.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
        if rc != SQLITE_OK {
            let msg = unsafe { CStr::from_ptr((l.api.errmsg)(h)) }.to_string_lossy().into_owned();
            Err(format!("exec failed: {} ({})", msg, rc))
        } else {
            Ok(())
        }
    }

    /// run statements that produce no rows (CREATE/INSERT/UPDATE/PRAGMA)
    pub fn execute(&self, sql: &str) -> Result<i64, String> {
        Self::exec_raw(self.l, self.h, sql)?;
        let n = unsafe { (self.l.api.changes)(self.h) };
        Ok(n as i64)
    }

    /// run a query, collect all rows
    pub fn query(&self, sql: &str) -> Result<Vec<Row>, String> {
        let l = self.l;
        let cs = CString::new(sql).map_err(|_| "bad sql".to_string())?;
        let mut stmt: SqlStmt = std::ptr::null_mut();
        let rc = unsafe { (l.api.prepare_v2)(self.h, cs.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) };
        if rc != SQLITE_OK {
            let msg = unsafe { CStr::from_ptr((l.api.errmsg)(self.h)) }.to_string_lossy().into_owned();
            return Err(format!("prepare failed: {} ({})", msg, rc));
        }
        let mut rows = Vec::new();
        loop {
            let rc = unsafe { (l.api.step)(stmt) };
            if rc == SQLITE_DONE {
                break;
            }
            if rc != SQLITE_ROW {
                let msg = unsafe { CStr::from_ptr((l.api.errmsg)(self.h)) }.to_string_lossy().into_owned();
                unsafe { (l.api.finalize)(stmt) };
                return Err(format!("step failed: {} ({})", msg, rc));
            }
            let n = unsafe { (l.api.column_count)(stmt) };
            let mut cols = Vec::with_capacity(n as usize);
            for i in 0..n {
                cols.push(read_col(l, stmt, i));
            }
            rows.push(Row { cols });
        }
        unsafe { (l.api.finalize)(stmt) };
        Ok(rows)
    }

    /// run a single parameterized statement (INSERT/UPDATE/DELETE or a scalar SELECT)
    pub fn exec(&self, sql: &str, params: &[Value]) -> Result<Option<Row>, String> {
        let l = self.l;
        let cs = CString::new(sql).map_err(|_| "bad sql".to_string())?;
        let mut stmt: SqlStmt = std::ptr::null_mut();
        let rc = unsafe { (l.api.prepare_v2)(self.h, cs.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) };
        if rc != SQLITE_OK {
            let msg = unsafe { CStr::from_ptr((l.api.errmsg)(self.h)) }.to_string_lossy().into_owned();
            return Err(format!("prepare failed: {} ({})", msg, rc));
        }
        for (i, p) in params.iter().enumerate() {
            let idx = (i + 1) as c_int;
            let r = match p {
                Value::Null => unsafe { (l.api.bind_null)(stmt, idx) },
                Value::Int(v) => unsafe { (l.api.bind_int64)(stmt, idx, *v) },
                Value::Real(v) => unsafe { (l.api.bind_double)(stmt, idx, *v) },
                Value::Text(s) => {
                    let c = CString::new(s.as_str()).unwrap_or_default();
                    // SQLITE_TRANSIENT is (-1) as a destructor pointer per the
                    // C header: SQLite copies the string itself. (0/null would
                    // be SQLITE_STATIC — no copy, and the CString dies at the
                    // end of this arm → dangling read at step time.)
                    let transient: *const c_void = (-1i32) as *const c_void;
                    let rc2 = unsafe { (l.api.bind_text)(stmt, idx, c.as_ptr(), c.as_bytes().len() as c_int, transient) };
                    rc2
                }
            };
            if r != SQLITE_OK {
                unsafe { (l.api.finalize)(stmt) };
                return Err(format!("bind {} failed ({})", idx, r));
            }
        }
        let rc = unsafe { (l.api.step)(stmt) };
        let out = if rc == SQLITE_ROW {
            let n = unsafe { (l.api.column_count)(stmt) };
            let mut cols = Vec::with_capacity(n as usize);
            for i in 0..n {
                cols.push(read_col(l, stmt, i));
            }
            Some(Row { cols })
        } else {
            None
        };
        unsafe { (l.api.finalize)(stmt) };
        if rc != SQLITE_ROW && rc != SQLITE_DONE {
            let msg = unsafe { CStr::from_ptr((l.api.errmsg)(self.h)) }.to_string_lossy().into_owned();
            return Err(format!("step failed: {} ({})", msg, rc));
        }
        Ok(out)
    }

    /// run a parameterized statement, collect all rows
    pub fn query_exec(&self, sql: &str, params: &[Value]) -> Result<Vec<Row>, String> {
        let l = self.l;
        let cs = CString::new(sql).map_err(|_| "bad sql".to_string())?;
        let mut stmt: SqlStmt = std::ptr::null_mut();
        let rc = unsafe { (l.api.prepare_v2)(self.h, cs.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) };
        if rc != SQLITE_OK {
            let msg = unsafe { CStr::from_ptr((l.api.errmsg)(self.h)) }.to_string_lossy().into_owned();
            return Err(format!("prepare failed: {} ({})", msg, rc));
        }
        for (i, p) in params.iter().enumerate() {
            let idx = (i + 1) as c_int;
            let r = match p {
                Value::Null => unsafe { (l.api.bind_null)(stmt, idx) },
                Value::Int(v) => unsafe { (l.api.bind_int64)(stmt, idx, *v) },
                Value::Real(v) => unsafe { (l.api.bind_double)(stmt, idx, *v) },
                Value::Text(s) => {
                    let c = CString::new(s.as_str()).unwrap_or_default();
                    let transient: *const c_void = (-1i32) as *const c_void;
                    let rc2 = unsafe { (l.api.bind_text)(stmt, idx, c.as_ptr(), c.as_bytes().len() as c_int, transient) };
                    rc2
                }
            };
            if r != SQLITE_OK {
                unsafe { (l.api.finalize)(stmt) };
                return Err(format!("bind {} failed ({})", idx, r));
            }
        }
        let mut rows = Vec::new();
        loop {
            let rc = unsafe { (l.api.step)(stmt) };
            if rc == SQLITE_DONE {
                break;
            }
            if rc != SQLITE_ROW {
                let msg = unsafe { CStr::from_ptr((l.api.errmsg)(self.h)) }.to_string_lossy().into_owned();
                unsafe { (l.api.finalize)(stmt) };
                return Err(format!("step failed: {} ({})", msg, rc));
            }
            let n = unsafe { (l.api.column_count)(stmt) };
            let mut cols = Vec::with_capacity(n as usize);
            for i in 0..n {
                cols.push(read_col(l, stmt, i));
            }
            rows.push(Row { cols });
        }
        unsafe { (l.api.finalize)(stmt) };
        Ok(rows)
    }

    pub fn version(&self) -> String {
        let l = self.l;
        unsafe { CStr::from_ptr((l.api.libversion)()) }.to_string_lossy().into_owned()
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        let l = self.l;
        unsafe { (l.api.close_v2)(self.h) };
    }
}

// a connection is driven from one thread at a time (server world threads)
unsafe impl Send for Db {}

/// one-shot convenience: open, run, close
pub fn run<T>(path: &str, f: impl FnOnce(&Db) -> Result<T, String>) -> Result<T, String> {
    let db = Db::open(path)?;
    let r = f(&db);
    drop(db);
    r
}
