use rusqlite::{Connection, OpenFlags};
fn main() {
    let p = std::env::args().nth(1).unwrap();
    let c = Connection::open_with_flags(&p, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let key: String = "513ge593d49928d46ggb9ggc9d8e:4254c85:f8e426eg8b92843b2gg547195:8"
        .bytes()
        .map(|b| (b - 1) as char)
        .collect();
    c.pragma_update(None, "key", &key).unwrap();
    for t in std::env::args().skip(2) {
        let s: String = c
            .query_row("SELECT sql FROM sqlite_master WHERE name=?1", [&t], |r| {
                r.get(0)
            })
            .unwrap();
        println!("{s}\n");
    }
    // One real row for comparison.
    let mut st = c
        .prepare("SELECT * FROM djmdContent WHERE rb_local_deleted=0 LIMIT 1")
        .unwrap();
    let names: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
    let mut rows = st.query([]).unwrap();
    if let Some(r) = rows.next().unwrap() {
        for (i, n) in names.iter().enumerate() {
            let v: rusqlite::types::Value = r.get(i).unwrap();
            println!("{n} = {v:?}");
        }
    }
}
