use rusqlite::types::Value;
fn size(s: &str) -> Option<i64> {
    let (number, unit) = [
        ("mb", 1048576),
        ("kb", 1024),
        ("gb", 1073741824),
        ("b", 1),
        ("", 1),
    ]
    .into_iter()
    .find_map(|(suffix, m)| s.strip_suffix(suffix).map(|n| (n, m)))?;
    number
        .parse::<i64>()
        .ok()?
        .checked_mul(unit)
        .filter(|n| *n >= 0)
}
pub(super) fn parse(query: &str) -> (String, String, Vec<Value>) {
    let q = query.to_lowercase();
    let mut args = vec![Value::Null; 5];
    let mut sql = String::new();
    if q.len() >= 2 && q.starts_with('"') && q.ends_with('"') {
        return (q[1..q.len() - 1].into(), sql, args);
    }
    let mut words = vec![];
    let mut quoted = false;
    for word in q.split(|c: char| {
        if c == '"' {
            quoted = !quoted;
        }
        c.is_whitespace() && !quoted
    }) {
        if word.is_empty() {
            continue;
        }
        let (op, val) = word.split_once(':').unwrap_or((word, ""));
        let v = val.trim_matches('"');
        let clause = match (op, v) {
            ("today", "") if word == "today" => {
                "date(updated,'unixepoch','localtime')=date('now','localtime')"
            }
            ("type", "image" | "images") => {
                "(kind='image' OR (kind='files' AND all_images(text,file_kinds)))"
            }
            ("type", "text") => "kind IN ('text','link','email')",
            ("type", "files" | "file") => "kind='files'",
            ("type", "link" | "links") => "kind='link'",
            ("type", "email") => "kind='email'",
            ("pinned", "yes" | "true") => "pinned=1",
            ("pinned", "no" | "false") => "pinned=0",
            ("app", v) if !v.is_empty() && args.len() < 32 => {
                args.push(v.to_string().into());
                sql.push_str(&format!(
                    " AND instr(lower(source||' '||source_exe),?{})>0",
                    args.len()
                ));
                continue;
            }
            ("collection", v) if !v.is_empty() && args.len() < 32 => {
                args.push(v.to_string().into());
                sql.push_str(&format!(" AND id IN (SELECT clip FROM members JOIN collections ON collections.id=members.collection WHERE label=?{})",args.len()));
                continue;
            }
            ("size", v)
                if v.starts_with(['>', '<'])
                    && args.len() < 32
                    && let Some(n) = size(&v[1..]) =>
            {
                args.push(n.into());
                sql.push_str(&format!(
                    " AND coalesce(length(payload),length(cast(text AS blob))) {} ?{}",
                    &v[..1],
                    args.len()
                ));
                continue;
            }
            _ => {
                words.push(word);
                continue;
            }
        };
        sql.push_str(" AND ");
        sql.push_str(clause);
    }
    let text = if sql.is_empty() {
        q
    } else {
        words.join(" ").trim_matches('"').to_owned()
    };
    (text, sql, args)
}
