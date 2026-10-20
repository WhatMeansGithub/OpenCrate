// Temporary probe (not committed): rows that differ between two master.db
// copies. Skips agentRegistry (credentials) and cloud tables; reads only
// localUpdateCount from agentRegistry.
use std::collections::BTreeSet;
fn open(p: &str) -> rusqlite::Connection {
    let c = rusqlite::Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let key: String = "513ge593d49928d46ggb9ggc9d8e:4254c85:f8e426eg8b92843b2gg547195:8".bytes().map(|b| (b - 1) as char).collect();
    c.pragma_update(None, "key", &key).unwrap();
    c
}
fn rows(c: &rusqlite::Connection, t: &str) -> (Vec<String>, BTreeSet<String>) {
    let mut s = c.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
    let cols: Vec<String> = s.column_names().iter().map(|x| x.to_string()).collect();
    let n = cols.len();
    let set = s.query_map([], |r| {
        Ok((0..n).map(|i| match r.get_ref(i).unwrap() {
            rusqlite::types::ValueRef::Null => "∅".to_string(),
            rusqlite::types::ValueRef::Integer(v) => v.to_string(),
            rusqlite::types::ValueRef::Real(v) => v.to_string(),
            rusqlite::types::ValueRef::Text(v) => String::from_utf8_lossy(v).into_owned(),
            rusqlite::types::ValueRef::Blob(v) => format!("<blob {}>", v.len()),
        }).collect::<Vec<_>>().join(" | "))
    }).unwrap().map(|x| x.unwrap()).collect();
    (cols, set)
}
fn main() {
    let a = open(&std::env::args().nth(1).unwrap());
    let b = open(&std::env::args().nth(2).unwrap());
    let usn = |c: &rusqlite::Connection| -> i64 { c.query_row("SELECT int_1 FROM agentRegistry WHERE registry_id='localUpdateCount'", [], |r| r.get(0)).unwrap() };
    println!("localUpdateCount {} -> {}", usn(&a), usn(&b));
    let tables: Vec<String> = a.prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name").unwrap()
        .query_map([], |r| r.get(0)).unwrap().map(|x| x.unwrap()).collect();
    for t in tables {
        if t == "agentRegistry" || t.to_lowercase().contains("cloud") { continue; }
        let (cols, ra) = rows(&a, &t);
        let (_, rb) = rows(&b, &t);
        let gone: Vec<_> = ra.difference(&rb).collect();
        let new: Vec<_> = rb.difference(&ra).collect();
        if gone.is_empty() && new.is_empty() { continue; }
        println!("== {t}  ({} removed, {} added)\n   cols: {}", gone.len(), new.len(), cols.join(" | "));
        for g in gone.iter().take(12) { println!("  - {g}"); }
        for n in new.iter().take(12) { println!("  + {n}"); }
    }
}
