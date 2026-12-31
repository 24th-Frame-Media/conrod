//! Exercised against the photographer's own `conrod.db`, when one exists.
//! Local-only: skips (not fails) when there is no real database, which is
//! true for CI and for anyone else's checkout.
//!
//! The live file is never opened read-write: it's opened SQLITE_OPEN_READONLY
//! and `VACUUM INTO` copies a consistent snapshot (WAL content included) to a
//! throwaway temp file, which is what the rest of the test then drives
//! through the normal, read-write `connect()`.

use rusqlite::{Connection, OpenFlags};

#[test]
fn real_database_reads_cleanly() {
    let real = conrod_store::db_path();
    if !real.exists() {
        eprintln!("no real database at {}; skipping", real.display());
        return;
    }

    let dir = std::env::temp_dir().join(format!("conrod-store-real-db-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("conrod.db");
    if copy.exists() {
        std::fs::remove_file(&copy).unwrap();
    }

    {
        let readonly = Connection::open_with_flags(&real, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open the live database read-only");
        readonly
            .execute("VACUUM INTO ?", [copy.to_str().unwrap()])
            .expect("VACUUM INTO the temp copy");
    }

    let conn = conrod_store::connect(Some(&copy)).expect("open the copy read-write");

    // Every row of every table the app reads, whatever wrote it.
    for table in ["jobs", "images", "detections"] {
        let mut stmt = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        let mut read = 0usize;
        while let Some(row) = rows.next().unwrap() {
            for at in 0..columns {
                row.get_ref(at).unwrap();
            }
            read += 1;
        }
        let counted: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        eprintln!("{table}: {read} rows read");
        assert_eq!(read as i64, counted);
    }
}
