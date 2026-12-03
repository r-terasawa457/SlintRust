//! Embedded SQLite (`rusqlite` bundled), CSV, and JSON data engine with:
//! - Rich multi-table sample database (including a 16-column wide table!)
//! - Schema introspection (`sqlite_master` + `PRAGMA table_info`)
//! - Non-blocking SQL execution + real `rusqlite::InterruptHandle` cancellation
//! - CSV / JSON import into in-memory SQLite tables for full SQL querying
//! - Inline cell `UPDATE` by `rowid` & CSV / JSON export

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, InterruptHandle};
use serde::{Deserialize, Serialize};
use ui_kit::dynamic_table::{CellValue, ColumnTypeTag, DynamicColumnSpec, DynamicTableState};

#[derive(Debug, Clone)]
pub struct TableColumnInfo {
    pub name: String,
    pub decl_type: String,
    pub notnull: bool,
    pub dflt_value: Option<String>,
    pub is_pk: bool,
}

#[derive(Debug, Clone)]
pub struct TableSchemaInfo {
    pub name: String,
    pub row_count: usize,
    pub columns: Vec<TableColumnInfo>,
}

#[derive(Debug, Clone)]
pub struct QueryExecutionResult {
    pub columns: Vec<DynamicColumnSpec>,
    pub rows: Vec<Vec<CellValue>>,
    pub rowids: Vec<Option<i64>>,
    pub elapsed_ms: f64,
    pub source_table: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryHistoryEntry {
    pub sql: String,
    pub elapsed_ms: f64,
    pub row_count: usize,
    pub error: Option<String>,
}

/// Create an in-memory SQLite database pre-populated with 4 diverse realistic tables
/// (including `wide_analytics_16col` to stress-test runtime dynamic N-column switching & scroll).
pub fn open_sample_database() -> Result<Connection, String> {
    let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
    conn.execute_batch(
        "
        CREATE TABLE orders (
            id INTEGER PRIMARY KEY,
            customer TEXT NOT NULL,
            product TEXT NOT NULL,
            category TEXT NOT NULL,
            amount REAL NOT NULL,
            status TEXT NOT NULL
        );
        CREATE TABLE customers (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            region TEXT NOT NULL,
            tier TEXT NOT NULL,
            balance REAL,
            active INTEGER NOT NULL
        );
        CREATE TABLE telemetry_metrics (
            id INTEGER PRIMARY KEY,
            host TEXT NOT NULL,
            renderer TEXT NOT NULL,
            fps REAL NOT NULL,
            frame_ms REAL,
            rss_mib REAL NOT NULL,
            cpu_pct REAL,
            note TEXT
        );
        CREATE TABLE wide_analytics_16col (
            id INTEGER PRIMARY KEY,
            region TEXT,
            service TEXT,
            env TEXT,
            p50_ms REAL,
            p95_ms REAL,
            p99_ms REAL,
            rps INTEGER,
            err_rate REAL,
            cpu_pct REAL,
            mem_mib REAL,
            disk_iops INTEGER,
            net_mbps REAL,
            cache_hit REAL,
            owner TEXT,
            status TEXT
        );
        ",
    )
    .map_err(|e| e.to_string())?;

    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;

    // 1. orders (500 rows)
    {
        let mut stmt = tx
            .prepare("INSERT INTO orders (customer, product, category, amount, status) VALUES (?1, ?2, ?3, ?4, ?5)")
            .map_err(|e| e.to_string())?;
        let customers = ["東京テック", "大阪クラウド", "札幌システムズ", "福岡ラボ", "Global Corp", "Nordic AI"];
        let products = ["Slint Pro License", "Wayland SDK", "Edge Sensor", "GPU Node", "Audit Suite"];
        let cats = ["Software", "Hardware", "Cloud", "Support"];
        let statuses = ["Paid", "Pending", "Shipped", "Refunded"];
        for i in 0..500usize {
            let amount = 1200.0 + ((i * 73) % 48000) as f64 + (i % 9) as f64 * 0.5;
            stmt.execute(rusqlite::params![
                customers[i % customers.len()],
                products[i % products.len()],
                cats[i % cats.len()],
                amount,
                statuses[i % statuses.len()],
            ])
            .map_err(|e| e.to_string())?;
        }
    }

    // 2. customers (120 rows)
    {
        let mut stmt = tx
            .prepare("INSERT INTO customers (name, region, tier, balance, active) VALUES (?1, ?2, ?3, ?4, ?5)")
            .map_err(|e| e.to_string())?;
        let regions = ["関東", "関西", "北海道", "九州", "EMEA", "NA"];
        let tiers = ["Enterprise", "Growth", "Starter"];
        for i in 0..120usize {
            let bal: Option<f64> = if i.is_multiple_of(11) {
                None
            } else {
                Some(5000.0 + ((i * 913) % 95000) as f64)
            };
            stmt.execute(rusqlite::params![
                format!("顧客 #{:03}", i + 1),
                regions[i % regions.len()],
                tiers[i % tiers.len()],
                bal,
                i32::from(!i.is_multiple_of(7)),
            ])
            .map_err(|e| e.to_string())?;
        }
    }

    // 3. telemetry_metrics (1,000 rows, with realistic NULLs)
    {
        let mut stmt = tx
            .prepare("INSERT INTO telemetry_metrics (host, renderer, fps, frame_ms, rss_mib, cpu_pct, note) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")
            .map_err(|e| e.to_string())?;
        let hosts = ["kubuntu-26-01", "kubuntu-26-02", "win11-dev-01", "ci-ubuntu-22"];
        let renderers = ["FemtoVG", "Skia-GL", "WGPU-30", "Software"];
        for i in 0..1_000usize {
            let fps = 48.0 + ((i * 17) % 14) as f64 + (i % 5) as f64 * 0.2;
            let frame_ms: Option<f64> = if i.is_multiple_of(19) {
                None
            } else {
                Some(1000.0 / fps)
            };
            let rss = 64.0 + ((i * 29) % 110) as f64;
            let cpu: Option<f64> = if i.is_multiple_of(23) {
                None
            } else {
                Some(4.0 + ((i * 13) % 45) as f64)
            };
            let note: Option<&str> = if i.is_multiple_of(5) {
                Some("HiDPI 1.25x Wayland")
            } else {
                None
            };
            stmt.execute(rusqlite::params![
                hosts[i % hosts.len()],
                renderers[i % renderers.len()],
                fps,
                frame_ms,
                rss,
                cpu,
                note,
            ])
            .map_err(|e| e.to_string())?;
        }
    }

    // 4. wide_analytics_16col (200 rows x 16 columns)
    {
        let mut stmt = tx
            .prepare(
                "INSERT INTO wide_analytics_16col
                 (region, service, env, p50_ms, p95_ms, p99_ms, rps, err_rate, cpu_pct, mem_mib, disk_iops, net_mbps, cache_hit, owner, status)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
            )
            .map_err(|e| e.to_string())?;
        let regions = ["ap-northeast-1", "us-west-2", "eu-central-1"];
        let services = ["gateway", "indexer", "auth", "billing", "telemetry"];
        let envs = ["prod", "staging"];
        let owners = ["佐藤", "鈴木", "高橋", "Alex", "Mina"];
        let statuses = ["Healthy", "Degraded", "Warning"];
        for i in 0..200usize {
            let p50 = 4.0 + (i % 25) as f64;
            stmt.execute(rusqlite::params![
                regions[i % regions.len()],
                services[i % services.len()],
                envs[i % envs.len()],
                p50,
                p50 * 2.4,
                p50 * 4.1,
                250 + ((i * 41) % 3500) as i64,
                ((i % 15) as f64) * 0.08,
                12.0 + ((i * 7) % 68) as f64,
                128.0 + ((i * 19) % 1024) as f64,
                400 + ((i * 37) % 6000) as i64,
                25.0 + ((i * 11) % 450) as f64,
                82.0 + (i % 18) as f64,
                owners[i % owners.len()],
                statuses[i % statuses.len()],
            ])
            .map_err(|e| e.to_string())?;
        }
    }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(conn)
}

pub fn introspect_schema(conn: &Connection) -> Result<Vec<TableSchemaInfo>, String> {
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .map_err(|e| e.to_string())?;
    let names: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();

    let mut tables = Vec::with_capacity(names.len());
    for name in names {
        let safe = quote_ident(&name);
        let row_count: usize = conn
            .query_row(&format!("SELECT COUNT(*) FROM {safe}"), [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            .max(0) as usize;

        let mut col_stmt = conn
            .prepare(&format!("PRAGMA table_info({safe})"))
            .map_err(|e| e.to_string())?;
        let columns: Vec<TableColumnInfo> = col_stmt
            .query_map([], |r| {
                Ok(TableColumnInfo {
                    name: r.get::<_, String>(1)?,
                    decl_type: r.get::<_, String>(2)?,
                    notnull: r.get::<_, i64>(3).unwrap_or(0) != 0,
                    dflt_value: r.get::<_, Option<String>>(4).unwrap_or(None),
                    is_pk: r.get::<_, i64>(5).unwrap_or(0) != 0,
                })
            })
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();

        tables.push(TableSchemaInfo {
            name,
            row_count,
            columns,
        });
    }
    Ok(tables)
}

/// Query a full table while also fetching hidden `rowid` so inline cell edits can `UPDATE`.
#[cfg(test)]
pub fn query_table_with_rowid(
    conn: &Connection,
    table_name: &str,
    limit: usize,
) -> Result<QueryExecutionResult, String> {
    query_table_with_rowid_page(conn, table_name, limit, 0).map(|(res, _)| res)
}

/// Query a paginated slice of a table while also returning total row count and hidden `rowid`.
pub fn query_table_with_rowid_page(
    conn: &Connection,
    table_name: &str,
    limit: usize,
    offset: usize,
) -> Result<(QueryExecutionResult, usize), String> {
    let t0 = Instant::now();
    let safe = quote_ident(table_name);
    let total_rows: usize = conn
        .query_row(&format!("SELECT COUNT(*) FROM {safe}"), [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0)
        .max(0) as usize;

    // Get declared column types via PRAGMA table_info
    let mut col_types = Vec::new();
    {
        let mut p = conn
            .prepare(&format!("PRAGMA table_info({safe})"))
            .map_err(|e| e.to_string())?;
        let iter = p
            .query_map([], |r| Ok((r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
            .map_err(|e| e.to_string())?;
        for pair in iter.flatten() {
            col_types.push(pair);
        }
    }

    let sql_with_rowid = format!("SELECT rowid, * FROM {safe} LIMIT {limit} OFFSET {offset}");
    let (mut stmt, has_rowid) = match conn.prepare(&sql_with_rowid) {
        Ok(s) => (s, true),
        Err(_) => {
            let fallback_sql = format!("SELECT * FROM {safe} LIMIT {limit} OFFSET {offset}");
            (conn.prepare(&fallback_sql).map_err(|e| e.to_string())?, false)
        }
    };
    let col_count = stmt.column_count();
    let start_col = if has_rowid { 1 } else { 0 };
    let mut columns = Vec::with_capacity(col_count.saturating_sub(start_col));
    for i in start_col..col_count {
        let name = stmt.column_name(i).unwrap_or("col").to_string();
        let tag = col_types
            .iter()
            .find(|(n, _)| n == &name)
            .map(|(_, ty)| ColumnTypeTag::from_sql_type(ty))
            .unwrap_or(ColumnTypeTag::Any);
        let width = default_col_width(&name, tag);
        columns.push(DynamicColumnSpec::new(name, tag, width));
    }

    let mut rows = Vec::new();
    let mut rowids = Vec::new();
    let mut query_rows = stmt.query([]).map_err(|e| e.to_string())?;
    while let Some(r) = query_rows.next().map_err(|e| e.to_string())? {
        let rowid = if has_rowid { r.get::<_, i64>(0).ok() } else { None };
        let mut cells = Vec::with_capacity(columns.len());
        for i in start_col..col_count {
            cells.push(value_ref_to_cell(r.get_ref(i).map_err(|e| e.to_string())?));
        }
        rowids.push(rowid);
        rows.push(cells);
    }

    Ok((
        QueryExecutionResult {
            columns,
            rows,
            rowids,
            elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
            source_table: Some(table_name.to_string()),
        },
        total_rows,
    ))
}

/// Execute arbitrary SQL (`SELECT` / `PRAGMA` / DML) and return dynamic columns & rows.
pub fn execute_sql_query(conn: &Connection, sql: &str) -> Result<QueryExecutionResult, String> {
    let t0 = Instant::now();
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return Err("SQL が空です".into());
    }

    let mut stmt = conn.prepare(trimmed).map_err(|e| format!("SQL エラー: {e}"))?;
    let col_count = stmt.column_count();
    if col_count == 0 {
        let affected = stmt.execute([]).map_err(|e| format!("SQL 実行エラー: {e}"))?;
        return Ok(QueryExecutionResult {
            columns: vec![DynamicColumnSpec::new("affected_rows", ColumnTypeTag::Integer, 140.0)],
            rows: vec![vec![CellValue::Int(affected as i64)]],
            rowids: vec![None],
            elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
            source_table: None,
        });
    }

    let mut col_names = Vec::with_capacity(col_count);
    for i in 0..col_count {
        col_names.push(stmt.column_name(i).unwrap_or("col").to_string());
    }

    let mut rows = Vec::new();
    let mut inferred_types = vec![ColumnTypeTag::Any; col_count];
    let mut query_rows = stmt.query([]).map_err(|e| format!("SQL 実行エラー: {e}"))?;
    while let Some(r) = query_rows.next().map_err(|e| format!("SQL 実行エラー: {e}"))? {
        let mut cells = Vec::with_capacity(col_count);
        for (i, inferred) in inferred_types.iter_mut().enumerate() {
            let val = value_ref_to_cell(r.get_ref(i).map_err(|e| e.to_string())?);
            if *inferred == ColumnTypeTag::Any {
                *inferred = match val {
                    CellValue::Int(_) => ColumnTypeTag::Integer,
                    CellValue::Float(_) => ColumnTypeTag::Real,
                    CellValue::Text(_) => ColumnTypeTag::Text,
                    CellValue::Blob(_) => ColumnTypeTag::Blob,
                    CellValue::Null => ColumnTypeTag::Any,
                };
            }
            cells.push(val);
        }
        rows.push(cells);
    }

    let columns = col_names
        .into_iter()
        .zip(inferred_types)
        .map(|(name, tag)| {
            let w = default_col_width(&name, tag);
            DynamicColumnSpec::new(name, tag, w)
        })
        .collect();
    let rowids = vec![None; rows.len()];

    Ok(QueryExecutionResult {
        columns,
        rows,
        rowids,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        source_table: None,
    })
}

/// Persist an inline cell edit back to SQLite via `UPDATE <table> SET <col> = ?1 WHERE rowid = ?2`.
pub fn update_cell_in_sqlite(
    conn: &Connection,
    table_name: &str,
    column_name: &str,
    rowid: i64,
    value: &CellValue,
) -> Result<(), String> {
    let sql = format!(
        "UPDATE {} SET {} = ?1 WHERE rowid = ?2",
        quote_ident(table_name),
        quote_ident(column_name)
    );
    match value {
        CellValue::Null => conn.execute(&sql, rusqlite::params![rusqlite::types::Null, rowid]),
        CellValue::Int(v) => conn.execute(&sql, rusqlite::params![v, rowid]),
        CellValue::Float(v) => conn.execute(&sql, rusqlite::params![v, rowid]),
        CellValue::Text(s) => conn.execute(&sql, rusqlite::params![s, rowid]),
        CellValue::Blob(_) => {
            return Err("BLOB セルはテキスト編集で上書きできません".into());
        }
    }
    .map_err(|e| format!("セル更新に失敗しました: {e}"))?;
    Ok(())
}

/// Insert a new row with schema-aware defaults (handling `NOT NULL` columns cleanly)
/// and return `(rowid, cells)` as stored by SQLite.
pub fn insert_row_in_sqlite(
    conn: &Connection,
    table_name: &str,
) -> Result<(i64, Vec<CellValue>), String> {
    let safe_table = quote_ident(table_name);
    let mut col_stmt = conn
        .prepare(&format!("PRAGMA table_info({safe_table})"))
        .map_err(|e| format!("テーブル情報取得エラー: {e}"))?;
    let cols: Vec<TableColumnInfo> = col_stmt
        .query_map([], |r| {
            Ok(TableColumnInfo {
                name: r.get::<_, String>(1)?,
                decl_type: r.get::<_, String>(2)?,
                notnull: r.get::<_, i64>(3).unwrap_or(0) != 0,
                dflt_value: r.get::<_, Option<String>>(4).unwrap_or(None),
                is_pk: r.get::<_, i64>(5).unwrap_or(0) != 0,
            })
        })
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .collect();
    if cols.is_empty() {
        return Err("対象テーブルにカラムが存在しません".into());
    }

    let pk_count = cols.iter().filter(|c| c.is_pk).count();
    let mut insert_cols = Vec::new();
    let mut insert_vals: Vec<SqlValue> = Vec::new();

    for c in &cols {
        // Single INTEGER PRIMARY KEY is an alias for rowid: let SQLite auto-assign it.
        if pk_count == 1 && c.is_pk && c.decl_type.eq_ignore_ascii_case("INTEGER") {
            continue;
        }
        if c.notnull && c.dflt_value.is_none() {
            let tag = ColumnTypeTag::from_sql_type(&c.decl_type);
            let val = match tag {
                ColumnTypeTag::Integer => SqlValue::Integer(0),
                ColumnTypeTag::Real => SqlValue::Real(0.0),
                ColumnTypeTag::Blob => SqlValue::Blob(Vec::new()),
                ColumnTypeTag::Text | ColumnTypeTag::Any => SqlValue::Text(String::new()),
            };
            insert_cols.push(quote_ident(&c.name));
            insert_vals.push(val);
        }
    }

    if insert_cols.is_empty() {
        conn.execute(&format!("INSERT INTO {safe_table} DEFAULT VALUES"), [])
            .map_err(|e| format!("行の挿入に失敗しました: {e}"))?;
    } else {
        let placeholders = (1..=insert_cols.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "INSERT INTO {safe_table} ({}) VALUES ({placeholders})",
            insert_cols.join(", ")
        );
        conn.execute(&sql, rusqlite::params_from_iter(insert_vals.iter()))
            .map_err(|e| format!("行の挿入に失敗しました: {e}"))?;
    }

    let rowid = conn.last_insert_rowid();
    let select_sql = format!("SELECT * FROM {safe_table} WHERE rowid = ?1");
    let mut stmt = conn.prepare(&select_sql).map_err(|e| e.to_string())?;
    let col_count = stmt.column_count();
    let row = stmt
        .query_row([rowid], |r| {
            let mut cells = Vec::with_capacity(col_count);
            for i in 0..col_count {
                cells.push(value_ref_to_cell(r.get_ref(i)?));
            }
            Ok(cells)
        })
        .map_err(|e| format!("挿入行の取得に失敗しました: {e}"))?;
    Ok((rowid, row))
}

/// Delete a row by `rowid`.
pub fn delete_row_in_sqlite(conn: &Connection, table_name: &str, rowid: i64) -> Result<(), String> {
    let sql = format!("DELETE FROM {} WHERE rowid = ?1", quote_ident(table_name));
    conn.execute(&sql, [rowid])
        .map_err(|e| format!("行の削除に失敗しました: {e}"))?;
    Ok(())
}

/// Re-insert a previously deleted row with its original `rowid` (for Undo).
pub fn reinsert_row_in_sqlite(
    conn: &Connection,
    table_name: &str,
    columns: &[DynamicColumnSpec],
    rowid: i64,
    values: &[CellValue],
) -> Result<(), String> {
    let safe_table = quote_ident(table_name);
    let mut col_names = Vec::with_capacity(columns.len() + 1);
    let mut params: Vec<SqlValue> = Vec::with_capacity(columns.len() + 1);
    col_names.push("rowid".to_string());
    params.push(SqlValue::Integer(rowid));

    for (col, val) in columns.iter().zip(values.iter()) {
        col_names.push(quote_ident(&col.name));
        params.push(cell_value_to_sql(val));
    }

    let placeholders = (1..=params.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "INSERT INTO {safe_table} ({}) VALUES ({placeholders})",
        col_names.join(", ")
    );
    conn.execute(&sql, rusqlite::params_from_iter(params.iter()))
        .map_err(|e| format!("削除行の復元に失敗しました: {e}"))?;
    Ok(())
}

fn cell_value_to_sql(v: &CellValue) -> SqlValue {
    match v {
        CellValue::Null => SqlValue::Null,
        CellValue::Int(i) => SqlValue::Integer(*i),
        CellValue::Float(f) => SqlValue::Real(*f),
        CellValue::Text(s) => SqlValue::Text(s.clone()),
        CellValue::Blob(b) => SqlValue::Blob(b.clone()),
    }
}

/// Infer SQLite column affinities (`INTEGER`, `REAL`, `TEXT`) from up to 1,000 sampled rows.
/// Empty strings / `"NULL"` tokens do not poison numeric columns; all-empty defaults to `TEXT`.
pub fn infer_column_types_from_strings(
    col_count: usize,
    sample_rows: &[Vec<Option<String>>],
) -> Vec<ColumnTypeTag> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Acc {
        Empty,
        Int,
        Real,
        Text,
    }
    let mut accs = vec![Acc::Empty; col_count];
    for row in sample_rows.iter().take(1_000) {
        for (i, acc) in accs.iter_mut().enumerate() {
            if *acc == Acc::Text {
                continue;
            }
            let Some(Some(raw)) = row.get(i) else {
                continue;
            };
            let t = raw.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("NULL") {
                continue;
            }
            if t.parse::<i64>().is_ok() {
                if *acc == Acc::Empty {
                    *acc = Acc::Int;
                }
            } else if let Ok(v) = t.parse::<f64>()
                && v.is_finite()
            {
                *acc = Acc::Real;
            } else {
                *acc = Acc::Text;
            }
        }
    }
    accs.into_iter()
        .map(|a| match a {
            Acc::Int => ColumnTypeTag::Integer,
            Acc::Real => ColumnTypeTag::Real,
            Acc::Empty | Acc::Text => ColumnTypeTag::Text,
        })
        .collect()
}

fn sql_affinity_name(tag: ColumnTypeTag) -> &'static str {
    match tag {
        ColumnTypeTag::Integer => "INTEGER",
        ColumnTypeTag::Real => "REAL",
        ColumnTypeTag::Blob => "BLOB",
        ColumnTypeTag::Text | ColumnTypeTag::Any => "TEXT",
    }
}

fn string_to_inferred_sql_value(raw: &str, tag: ColumnTypeTag) -> SqlValue {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("NULL") {
        return SqlValue::Null;
    }
    match tag {
        ColumnTypeTag::Integer => t
            .parse::<i64>()
            .map(SqlValue::Integer)
            .unwrap_or_else(|_| SqlValue::Text(raw.to_string())),
        ColumnTypeTag::Real => t
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(SqlValue::Real)
            .unwrap_or_else(|| SqlValue::Text(raw.to_string())),
        _ => SqlValue::Text(raw.to_string()),
    }
}

/// Import a CSV file directly into a new SQLite table using first-1,000-row type inference.
pub fn import_csv_into_sqlite(
    conn: &Connection,
    csv_path: &Path,
    table_name: &str,
) -> Result<usize, String> {
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_path(csv_path)
        .map_err(|e| format!("CSV 読込エラー: {e}"))?;

    let headers: Vec<String> = rdr
        .headers()
        .map_err(|e| format!("CSV ヘッダ解析エラー: {e}"))?
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let t = h.trim();
            if t.is_empty() {
                format!("col_{i}")
            } else {
                t.to_string()
            }
        })
        .collect();
    if headers.is_empty() {
        return Err("CSV にカラムが存在しません".into());
    }

    let mut sample_records: Vec<csv::StringRecord> = Vec::new();
    let mut sample_strings: Vec<Vec<Option<String>>> = Vec::new();
    let mut iter = rdr.records();
    for rec_res in iter.by_ref().take(1_000) {
        let rec = rec_res.map_err(|e| format!("CSV 行エラー: {e}"))?;
        let row_opt: Vec<Option<String>> = (0..headers.len())
            .map(|i| rec.get(i).map(|s| s.to_string()))
            .collect();
        sample_strings.push(row_opt);
        sample_records.push(rec);
    }

    let inferred = infer_column_types_from_strings(headers.len(), &sample_strings);
    let safe_table = quote_ident(table_name);
    let col_defs = headers
        .iter()
        .zip(inferred.iter())
        .map(|(h, &tag)| format!("{} {}", quote_ident(h), sql_affinity_name(tag)))
        .collect::<Vec<_>>()
        .join(", ");
    conn.execute(&format!("DROP TABLE IF EXISTS {safe_table}"), [])
        .map_err(|e| e.to_string())?;
    conn.execute(&format!("CREATE TABLE {safe_table} ({col_defs})"), [])
        .map_err(|e| e.to_string())?;

    let placeholders = (1..=headers.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let insert_sql = format!("INSERT INTO {safe_table} VALUES ({placeholders})");

    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let mut count = 0usize;
    {
        let mut stmt = tx.prepare(&insert_sql).map_err(|e| e.to_string())?;
        for rec in sample_records {
            let values: Vec<SqlValue> = (0..headers.len())
                .map(|i| string_to_inferred_sql_value(rec.get(i).unwrap_or(""), inferred[i]))
                .collect();
            stmt.execute(rusqlite::params_from_iter(values.iter()))
                .map_err(|e| e.to_string())?;
            count += 1;
        }
        for rec in iter {
            let rec = rec.map_err(|e| format!("CSV 行エラー: {e}"))?;
            let values: Vec<SqlValue> = (0..headers.len())
                .map(|i| string_to_inferred_sql_value(rec.get(i).unwrap_or(""), inferred[i]))
                .collect();
            stmt.execute(rusqlite::params_from_iter(values.iter()))
                .map_err(|e| e.to_string())?;
            count += 1;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(count)
}

/// Import a JSON array of objects directly into a new SQLite table with first-1,000-row type inference.
pub fn import_json_into_sqlite(
    conn: &Connection,
    json_path: &Path,
    table_name: &str,
) -> Result<usize, String> {
    let raw = std::fs::read_to_string(json_path).map_err(|e| format!("JSON 読込エラー: {e}"))?;
    let parsed: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("JSON 解析エラー: {e}"))?;
    let arr = parsed
        .as_array()
        .ok_or_else(|| "JSON のルートはオブジェクト配列である必要があります".to_string())?;
    if arr.is_empty() {
        return Err("JSON 配列が空です".into());
    }

    let mut keys = Vec::new();
    for item in arr {
        if let Some(obj) = item.as_object() {
            for k in obj.keys() {
                if !keys.contains(k) {
                    keys.push(k.clone());
                }
            }
        }
    }
    if keys.is_empty() {
        return Err("JSON オブジェクトにキーが見つかりません".into());
    }

    let sample_strings: Vec<Vec<Option<String>>> = arr
        .iter()
        .take(1_000)
        .map(|item| {
            let obj = item.as_object();
            keys.iter()
                .map(|k| {
                    obj.and_then(|m| m.get(k)).and_then(|v| match v {
                        serde_json::Value::Null => None,
                        serde_json::Value::String(s) => Some(s.clone()),
                        serde_json::Value::Number(n) => Some(n.to_string()),
                        other => Some(other.to_string()),
                    })
                })
                .collect()
        })
        .collect();
    let inferred = infer_column_types_from_strings(keys.len(), &sample_strings);

    let safe_table = quote_ident(table_name);
    let col_defs = keys
        .iter()
        .zip(inferred.iter())
        .map(|(k, &tag)| format!("{} {}", quote_ident(k), sql_affinity_name(tag)))
        .collect::<Vec<_>>()
        .join(", ");
    conn.execute(&format!("DROP TABLE IF EXISTS {safe_table}"), [])
        .map_err(|e| e.to_string())?;
    conn.execute(&format!("CREATE TABLE {safe_table} ({col_defs})"), [])
        .map_err(|e| e.to_string())?;

    let placeholders = (1..=keys.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let insert_sql = format!("INSERT INTO {safe_table} VALUES ({placeholders})");

    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let mut count = 0usize;
    {
        let mut stmt = tx.prepare(&insert_sql).map_err(|e| e.to_string())?;
        for item in arr {
            let obj = item.as_object();
            let vals: Vec<SqlValue> = keys
                .iter()
                .zip(inferred.iter())
                .map(|(k, &tag)| {
                    let Some(v) = obj.and_then(|m| m.get(k)) else {
                        return SqlValue::Null;
                    };
                    match v {
                        serde_json::Value::Null => SqlValue::Null,
                        serde_json::Value::Number(n) => match tag {
                            ColumnTypeTag::Integer => n
                                .as_i64()
                                .map(SqlValue::Integer)
                                .or_else(|| n.as_f64().map(SqlValue::Real))
                                .unwrap_or_else(|| SqlValue::Text(n.to_string())),
                            ColumnTypeTag::Real => n
                                .as_f64()
                                .map(SqlValue::Real)
                                .unwrap_or_else(|| SqlValue::Text(n.to_string())),
                            _ => SqlValue::Text(n.to_string()),
                        },
                        serde_json::Value::String(s) => string_to_inferred_sql_value(s, tag),
                        other => SqlValue::Text(other.to_string()),
                    }
                })
                .collect();
            stmt.execute(rusqlite::params_from_iter(vals.iter()))
                .map_err(|e| e.to_string())?;
            count += 1;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(count)
}

/// Load persisted SQL query history (JSON array, up to 50 entries).
pub fn load_query_history(path: &Path) -> Vec<QueryHistoryEntry> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut entries: Vec<QueryHistoryEntry> = serde_json::from_str(&raw).unwrap_or_default();
    entries.truncate(50);
    entries
}

/// Atomically persist SQL query history to disk.
pub fn save_query_history_atomic(path: &Path, entries: &[QueryHistoryEntry]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let slice = &entries[..entries.len().min(50)];
    let json = serde_json::to_string_pretty(slice).map_err(|e| e.to_string())?;
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    std::fs::write(&tmp, json.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn export_table_to_csv(table: &DynamicTableState, out_path: &Path) -> Result<usize, String> {
    let mut wtr = csv::Writer::from_path(out_path).map_err(|e| e.to_string())?;
    let headers: Vec<&str> = table.columns().iter().map(|c| c.name.as_str()).collect();
    wtr.write_record(&headers).map_err(|e| e.to_string())?;

    let count = table.visible_rows();
    for vrow in 0..count {
        if let Some((_, _, cells)) = table.get_visible_row(vrow) {
            let row_strings: Vec<String> = cells
                .iter()
                .map(|c| {
                    if c.is_null() {
                        String::new()
                    } else {
                        c.display_text()
                    }
                })
                .collect();
            wtr.write_record(&row_strings).map_err(|e| e.to_string())?;
        }
    }
    wtr.flush().map_err(|e| e.to_string())?;
    Ok(count)
}

pub fn export_table_to_json(table: &DynamicTableState, out_path: &Path) -> Result<usize, String> {
    let cols = table.columns();
    let count = table.visible_rows();
    let mut arr = Vec::with_capacity(count);
    for vrow in 0..count {
        if let Some((_, _, cells)) = table.get_visible_row(vrow) {
            let mut obj = serde_json::Map::new();
            for (c, val) in cols.iter().zip(cells.iter()) {
                let jv = match val {
                    CellValue::Null => serde_json::Value::Null,
                    CellValue::Int(i) => serde_json::json!(i),
                    CellValue::Float(f) => serde_json::json!(f),
                    CellValue::Text(s) => serde_json::Value::String(s.clone()),
                    CellValue::Blob(b) => serde_json::Value::String(format!("<BLOB {}B>", b.len())),
                };
                obj.insert(c.name.clone(), jv);
            }
            arr.push(serde_json::Value::Object(obj));
        }
    }
    let mut file = File::create(out_path).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(&arr).map_err(|e| e.to_string())?;
    file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    file.flush().map_err(|e| e.to_string())?;
    Ok(count)
}

pub fn get_interrupt_handle(conn: &Connection) -> InterruptHandle {
    conn.get_interrupt_handle()
}

fn value_ref_to_cell(v: ValueRef<'_>) -> CellValue {
    match v {
        ValueRef::Null => CellValue::Null,
        ValueRef::Integer(i) => CellValue::Int(i),
        ValueRef::Real(f) => CellValue::Float(f),
        ValueRef::Text(bytes) => CellValue::Text(String::from_utf8_lossy(bytes).into_owned()),
        ValueRef::Blob(bytes) => CellValue::Blob(bytes.to_vec()),
    }
}

fn default_col_width(name: &str, tag: ColumnTypeTag) -> f32 {
    if name == "id" {
        70.0
    } else if tag.is_numeric() {
        104.0
    } else {
        148.0
    }
}

fn quote_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_path(tag: &str, ext: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "slintrust_ds_{}_{nanos}_{tag}.{ext}",
            std::process::id()
        ))
    }

    #[test]
    fn sample_db_introspects_4_tables_and_runs_sql_group_by() {
        let conn = open_sample_database().unwrap();
        let schema = introspect_schema(&conn).unwrap();
        assert_eq!(schema.len(), 4);
        let wide = schema
            .iter()
            .find(|t| t.name == "wide_analytics_16col")
            .expect("wide table");
        assert_eq!(wide.columns.len(), 16);

        let res = execute_sql_query(
            &conn,
            "SELECT category, COUNT(*) AS cnt, ROUND(AVG(amount), 1) AS avg_amt FROM orders GROUP BY category ORDER BY cnt DESC",
        )
        .unwrap();
        assert_eq!(res.columns.len(), 3);
        assert_eq!(res.rows.len(), 4);
    }

    #[test]
    fn sqlite_interrupt_handle_cancels_heavy_recursive_query() {
        let conn = Connection::open_in_memory().unwrap();
        let handle = get_interrupt_handle(&conn);
        let killer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(8));
            handle.interrupt();
        });
        let err = execute_sql_query(
            &conn,
            "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM cnt WHERE x < 50000000) SELECT SUM(x) FROM cnt",
        );
        let _ = killer.join();
        assert!(err.is_err(), "interrupted query must return an error");
    }

    #[test]
    fn csv_and_json_roundtrip_with_japanese_utf8_and_inline_update() {
        let conn = open_sample_database().unwrap();
        // Inline update
        update_cell_in_sqlite(&conn, "orders", "status", 1, &CellValue::Text("Verified".into()))
            .unwrap();
        let check = execute_sql_query(&conn, "SELECT status FROM orders WHERE rowid = 1").unwrap();
        assert_eq!(check.rows[0][0], CellValue::Text("Verified".into()));

        // Export orders -> CSV -> re-import into new SQLite table
        let loaded = query_table_with_rowid(&conn, "orders", 25).unwrap();
        let state = DynamicTableState::from_data(loaded.columns, loaded.rows, loaded.rowids);
        let csv_path = temp_path("orders", "csv");
        let json_path = temp_path("orders", "json");
        assert_eq!(export_table_to_csv(&state, &csv_path).unwrap(), 25);
        assert_eq!(export_table_to_json(&state, &json_path).unwrap(), 25);

        let imported_csv = import_csv_into_sqlite(&conn, &csv_path, "imported_csv").unwrap();
        assert_eq!(imported_csv, 25);

        // SQLite VIEW (no rowid column) must load cleanly without error
        conn.execute_batch(
            "CREATE VIEW orders_summary_view AS SELECT category, COUNT(*) AS cnt FROM orders GROUP BY category;",
        )
        .unwrap();
        let view_res = query_table_with_rowid(&conn, "orders_summary_view", 50).unwrap();
        assert_eq!(view_res.columns.len(), 2);
        assert_eq!(view_res.rows.len(), 4);
        assert!(view_res.rowids.iter().all(|r| r.is_none()));
        let imported_json = import_json_into_sqlite(&conn, &json_path, "imported_json").unwrap();
        assert_eq!(imported_json, 25);

        let _ = std::fs::remove_file(&csv_path);
        let _ = std::fs::remove_file(&json_path);
    }

    #[test]
    fn csv_json_type_inference_and_row_insert_delete_reinsert() {
        let conn = open_sample_database().unwrap();

        // 1. Insert -> Delete -> Reinsert on `orders` (has NOT NULL columns)
        let before_cnt: i64 = conn
            .query_row("SELECT COUNT(*) FROM orders", [], |r| r.get(0))
            .unwrap();
        let (new_rowid, new_cells) = insert_row_in_sqlite(&conn, "orders").unwrap();
        assert!(new_rowid > 0);
        assert_eq!(new_cells.len(), 6);
        let after_ins: i64 = conn
            .query_row("SELECT COUNT(*) FROM orders", [], |r| r.get(0))
            .unwrap();
        assert_eq!(after_ins, before_cnt + 1);

        delete_row_in_sqlite(&conn, "orders", new_rowid).unwrap();
        let after_del: i64 = conn
            .query_row("SELECT COUNT(*) FROM orders", [], |r| r.get(0))
            .unwrap();
        assert_eq!(after_del, before_cnt);

        let loaded = query_table_with_rowid(&conn, "orders", 1).unwrap();
        reinsert_row_in_sqlite(&conn, "orders", &loaded.columns, new_rowid, &new_cells).unwrap();
        let after_reins: i64 = conn
            .query_row("SELECT COUNT(*) FROM orders", [], |r| r.get(0))
            .unwrap();
        assert_eq!(after_reins, before_cnt + 1);

        // 2. CSV type inference (int, int+real widening, empty/NULL not poisoning, text)
        let csv_path = temp_path("infer", "csv");
        std::fs::write(
            &csv_path,
            "id,score,label,empty_col\n1,10,alpha,\n2,2.5,beta,NULL\n10,,gamma,\n",
        )
        .unwrap();
        let rows_in = import_csv_into_sqlite(&conn, &csv_path, "typed_csv").unwrap();
        assert_eq!(rows_in, 3);
        let sorted = execute_sql_query(&conn, "SELECT id, score FROM typed_csv ORDER BY id DESC").unwrap();
        // Numeric ORDER BY: 10 > 2 > 1 (not lexicographical "2" > "10"!)
        assert_eq!(sorted.rows[0][0], CellValue::Int(10));
        assert_eq!(sorted.rows[1][0], CellValue::Int(2));
        assert_eq!(sorted.rows[1][1], CellValue::Float(2.5));

        // 3. JSON type inference
        let json_path = temp_path("infer", "json");
        std::fs::write(
            &json_path,
            r#"[{"id": 100, "ratio": 1.25, "name": "東京"}, {"id": 20, "ratio": null, "name": "大阪"}]"#,
        )
        .unwrap();
        assert_eq!(import_json_into_sqlite(&conn, &json_path, "typed_json").unwrap(), 2);
        let jres = execute_sql_query(&conn, "SELECT id, ratio FROM typed_json ORDER BY id ASC").unwrap();
        assert_eq!(jres.rows[0][0], CellValue::Int(20));
        assert_eq!(jres.rows[1][0], CellValue::Int(100));
        assert_eq!(jres.rows[1][1], CellValue::Float(1.25));

        // 4. Query history persistence roundtrip
        let hist_path = temp_path("history", "json");
        let entries = vec![QueryHistoryEntry {
            sql: "SELECT 1".into(),
            elapsed_ms: 0.4,
            row_count: 1,
            error: None,
        }];
        save_query_history_atomic(&hist_path, &entries).unwrap();
        let reloaded = load_query_history(&hist_path);
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].sql, "SELECT 1");

        let _ = std::fs::remove_file(&csv_path);
        let _ = std::fs::remove_file(&json_path);
        let _ = std::fs::remove_file(&hist_path);
    }
}
