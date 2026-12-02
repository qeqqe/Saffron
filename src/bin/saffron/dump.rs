use std::io::Write;

use saffron::{
    executor::{
        database::Database,
        ddl::{render_create_index, render_create_table},
        result::StatementResult,
    },
    planner::value::Value,
};

pub fn dump(db: &mut Database, only: Option<&str>, out: &mut dyn Write) -> Result<(), String> {
    let names: Vec<String> = match only {
        Some(name) => {
            let schema = db.catalog().get_table(name).map_err(|e| e.to_string())?;
            vec![schema.name.clone()]
        }
        None => db
            .catalog()
            .table_names()
            .into_iter()
            .map(str::to_string)
            .collect(),
    };

    let mut text = String::from("BEGIN;\n");
    for name in &names {
        let schema = db
            .catalog()
            .get_table(name)
            .map_err(|e| e.to_string())?
            .clone();
        text.push_str(&render_create_table(&schema));
        text.push_str(";\n");

        let columns: Vec<String> = schema
            .columns
            .iter()
            .map(|c| quote_ident(&c.name))
            .collect();
        let prefix = format!(
            "INSERT INTO {} ({}) VALUES (",
            quote_ident(&schema.name),
            columns.join(", ")
        );
        let select = format!(
            "SELECT {} FROM {}",
            columns.join(", "),
            quote_ident(&schema.name)
        );
        let rows = match db.execute(&select).map_err(|e| e.to_string())? {
            StatementResult::Rows { rows, .. } => rows,
            other => return Err(format!("unexpected result from {select}: {other}")),
        };
        for row in rows {
            let values = row
                .iter()
                .map(|v| literal(v).ok_or_else(|| non_finite(&schema.name, v)))
                .collect::<Result<Vec<_>, _>>()?;
            text.push_str(&prefix);
            text.push_str(&values.join(", "));
            text.push_str(");\n");
        }

        for index in db.catalog().indexes_on(&schema.name) {
            if !index.is_automatic() {
                text.push_str(&render_create_index(index, &schema));
                text.push_str(";\n");
            }
        }
        out.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        text.clear();
    }
    text.push_str("COMMIT;\n");
    out.write_all(text.as_bytes()).map_err(|e| e.to_string())
}

pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn literal(value: &Value) -> Option<String> {
    Some(match value {
        Value::Null => "NULL".to_string(),
        Value::Boolean(true) => "TRUE".to_string(),
        Value::Boolean(false) => "FALSE".to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Float(x) if x.is_finite() => format!("{x:?}"),
        Value::Float(_) => return None,
        Value::Text(s) => format!("'{}'", s.replace('\'', "''")),
    })
}

fn non_finite(table: &str, value: &Value) -> String {
    format!("table {table} holds the float {value}, which has no SQL literal")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_are_valid_sql() {
        assert_eq!(literal(&Value::Null).unwrap(), "NULL");
        assert_eq!(literal(&Value::Boolean(false)).unwrap(), "FALSE");
        assert_eq!(
            literal(&Value::Integer(i64::MIN)).unwrap(),
            "-9223372036854775808"
        );
        assert_eq!(literal(&Value::Float(2.0)).unwrap(), "2.0");
        assert_eq!(literal(&Value::Float(1e300)).unwrap(), "1e300");
        assert_eq!(literal(&Value::Float(-1.5e-7)).unwrap(), "-1.5e-7");
        assert_eq!(literal(&Value::Text("it's".into())).unwrap(), "'it''s'");
        assert_eq!(literal(&Value::Float(f64::NAN)), None);
        assert_eq!(literal(&Value::Float(f64::INFINITY)), None);
    }

    #[test]
    fn identifiers_double_their_quotes() {
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
    }
}
