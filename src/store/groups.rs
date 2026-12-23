use super::Store;
use rusqlite::{Result, params};
pub struct Group {
    pub id: i64,
    pub name: String,
    pub color: usize,
    pub count: i64,
}
impl Store {
    pub fn groups(&self) -> Result<Vec<Group>> {
        self.db.prepare("SELECT id,name,color,(SELECT count(*) FROM members WHERE collection=id) FROM collections ORDER BY id")?
            .query_map([],|r|Ok(Group{id:r.get(0)?,name:r.get(1)?,color:r.get::<_,i64>(2)? as usize,count:r.get(3)?}))?.collect()
    }
    pub fn group_save(
        &mut self,
        id: Option<i64>,
        name: &str,
        color: usize,
        ids: &[i64],
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        let params = params![name, name.to_lowercase(), color as i64];
        if let Some(id) = id {
            tx.execute(
                "UPDATE collections SET name=?1,label=?2,color=?3 WHERE id=?4",
                params![name, name.to_lowercase(), color as i64, id],
            )?;
        } else {
            tx.execute(
                "INSERT INTO collections(name,label,color) VALUES(?1,?2,?3)",
                params,
            )?;
            let gid = tx.last_insert_rowid();
            for clip in ids {
                tx.execute("INSERT INTO members VALUES(?1,?2)", params![gid, clip])?;
            }
        }
        tx.commit()
    }
    pub fn group_remove(&mut self, id: i64) -> Result<usize> {
        self.db.execute("DELETE FROM collections WHERE id=?1", [id])
    }
    pub fn group_members(&mut self, id: i64, ids: &[i64], add: bool) -> Result<()> {
        let tx = self.db.transaction()?;
        let sql = if add {
            "INSERT OR IGNORE INTO members VALUES(?1,?2)"
        } else {
            "DELETE FROM members WHERE collection=?1 AND clip=?2"
        };
        for clip in ids {
            tx.execute(sql, params![id, clip])?;
        }
        tx.commit()
    }
}
#[cfg(test)]
mod tests {
    use super::Store;
    use crate::clip::Clip;
    #[test]
    fn search_collections_and_retention() {
        let mut s = Store::open(std::path::Path::new(":memory:"), 100, 16).unwrap();
        let a = s
            .record(
                &Clip::text("Invoice 99".into(), "Google Chrome".into()),
                false,
                false,
            )
            .unwrap()
            .unwrap();
        s.record(
            &Clip::text("Invoice 19".into(), "Excel".into()),
            false,
            false,
        )
        .unwrap();
        s.pin(a).unwrap();
        s.group_save(None, "Work Notes", 2, &[a]).unwrap();
        let g = &s.groups().unwrap()[0];
        assert_eq!(g.count, 1);
        assert_eq!(
            s.list(
                "collection:\"Work Notes\" today pinned:yes app:chrome type:text size:>2b invoice"
            )
            .unwrap()[0]
                .id,
            a
        );
        assert_eq!(s.list("app:excel invoice").unwrap().len(), 1);
        assert!(s.list("size:>1mb").unwrap().is_empty());
        assert!(s.list("app:';--").unwrap().is_empty());
        s.group_members(g.id, &[a], false).unwrap();
        assert_eq!(s.groups().unwrap()[0].count, 0);
        s.group_members(g.id, &[a], true).unwrap();
        s.group_save(Some(g.id), "Clients", 1, &[]).unwrap();
        assert_eq!(s.list("collection:clients").unwrap().len(), 1);
        s.delete(a).unwrap();
        assert_eq!(s.groups().unwrap()[0].count, 0);
        s.group_remove(g.id).unwrap();
        assert!(s.groups().unwrap().is_empty());
    }
}
