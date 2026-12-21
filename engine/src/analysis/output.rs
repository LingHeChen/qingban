use super::{column::Value, table::Table};
use anyhow::{Context, Result};
use serde_json::{Value as Json, json};
use std::{io::Write, path::Path};
use tempfile::NamedTempFile;

/// A user-controlled row count alone doesn't bound a preview of a wide table.
pub fn preview(table: &Table, n: usize, bytes_left: &mut usize) -> Json {
    let columns: Vec<_> = table
        .columns
        .iter()
        .map(|col| json!({"name":col.name,"type":col.data.kind().label()}))
        .collect();
    let mut rows = vec![];
    'row: for i in 0..n.min(table.len()) {
        let id = table.id(i) as usize;
        let mut row = serde_json::Map::new();
        for col in &table.columns {
            let cell = col.data.at(id);
            let size = col.name.len()
                + match cell {
                    Value::Text(s) => s.len(),
                    _ => 24,
                };
            if size > *bytes_left {
                break 'row;
            }
            *bytes_left -= size;
            row.insert(col.name.clone(), cell.json(col.data.kind()));
        }
        rows.push(Json::Object(row));
    }
    json!({"rows":table.len(),"columns":columns,"truncated":rows.len()<table.len(),"preview":rows})
}

pub fn export(table: &Table, path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = NamedTempFile::new_in(parent).context("无法在输出目录创建临时文件")?;
    temp.write_all(b"\xef\xbb\xbf")?;
    {
        let mut writer = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .buffer_capacity(256 * 1024)
            .from_writer(&mut temp);
        writer.write_record(table.columns.iter().map(|c| c.name.as_str()))?;
        for i in 0..table.len() {
            let id = table.id(i) as usize;
            for col in &table.columns {
                let cell = col.data.at(id);
                match cell {
                    Value::Text(s) => writer.write_field(s)?,
                    Value::Null => writer.write_field("")?,
                    num => writer.write_field(num.format(col.data.kind()))?,
                }
            }
            writer.write_record(std::iter::empty::<&[u8]>())?;
        }
        writer.flush()?;
    }
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path)
        .context("无法保存 CSV，输出文件不能已存在")?;
    Ok(())
}
