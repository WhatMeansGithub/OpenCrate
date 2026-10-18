//! Krate's own library database (SQLite, via `rusqlite`).
//!
//! Stores the unified model plus Krate-only data (import sources, history).
//! Owns schema migrations. This is the ONLY database Krate writes freely;
//! DJ app databases are written exclusively through `convert` + `backup`.
