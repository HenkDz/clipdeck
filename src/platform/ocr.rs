use super::{Event, locations};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    sync::mpsc::{SyncSender, sync_channel},
    time::Duration,
};
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::System::WinRT::*,
};

fn recognize(png: &[u8]) -> Result<String, String> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|e| e.to_string())?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    let _apartment = Apartment;
    let mut image = super::image::decode_png(png)?;
    let mut run = || -> windows::core::Result<String> {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let limit = OcrEngine::MaxImageDimension()?;
        if image.width().max(image.height()) > limit {
            image = image.thumbnail(limit, limit);
        }
        let pixels = image.to_luma8();
        let writer = DataWriter::new()?;
        writer.WriteBytes(pixels.as_raw())?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &writer.DetachBuffer()?,
            BitmapPixelFormat::Gray8,
            pixels.width() as i32,
            pixels.height() as i32,
        )?;
        let result = engine.RecognizeAsync(&bitmap)?.get()?;
        let lines = result.Lines()?;
        let mut text = vec![];
        for i in 0..lines.Size()? {
            text.push(lines.GetAt(i)?.Text()?.to_string());
        }
        Ok(text.join("\r\n"))
    };
    run()
        .map_err(|e| format!("Windows OCR unavailable. Check installed recognition languages. {e}"))
}
fn save(db: &mut Connection, id: i64, hash: &[u8], body: &str) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    if tx.execute("INSERT OR IGNORE INTO image_text(clip_id,body) SELECT id,?3 FROM clips WHERE id=?1 AND kind='image' AND hash=?2",params![id,hash,body])?==1 && !body.is_empty(){
        tx.execute("UPDATE clips SET search=search||char(10)||?2 WHERE id=?1",params![id,body.to_lowercase()])?;
    }
    tx.commit()
}
fn process(db: &mut Connection, id: i64) -> Result<String, String> {
    let (data, hash): (Vec<u8>, Vec<u8>) = db
        .query_row(
            "SELECT payload,hash FROM clips WHERE kind='image' AND id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|e| e.to_string())?;
    let text = recognize(&data)?;
    save(db, id, &hash, &text).map_err(|e| e.to_string())?;
    Ok(text)
}
pub fn read(id: i64) -> Result<String, String> {
    let mut db = locations::database(false)?;
    if let Some(text) = db
        .query_row("SELECT body FROM image_text WHERE clip_id=?1", [id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?
    {
        return Ok(text);
    }
    process(&mut db, id)
}
pub fn worker(sender: async_channel::Sender<Event>) -> SyncSender<()> {
    let (tx, rx) = sync_channel(1);
    let _ = tx.try_send(());
    std::thread::spawn(move || {
        let Ok(mut db) = locations::database(false) else {
            return;
        };
        let mut failed = std::collections::HashSet::new();
        while rx.recv().is_ok() {
            let mut dirty = false;
            let mut last = std::time::Instant::now();
            'restart: loop {
                let ids = (|| -> rusqlite::Result<Vec<i64>> {
                    db.prepare("SELECT id FROM clips WHERE kind='image' AND NOT EXISTS(SELECT 1 FROM image_text WHERE clip_id=clips.id) ORDER BY id DESC")?.query_map([],|r|r.get(0))?.collect()
                })();
                let Ok(ids) = ids else { break };
                for id in ids {
                    if failed.contains(&id) {
                        continue;
                    }
                    if process(&mut db, id).is_err() {
                        failed.insert(id);
                    } else {
                        dirty = true;
                    }
                    if dirty && last.elapsed() > Duration::from_secs(2) {
                        let _ = sender.try_send(Event::Indexed);
                        dirty = false;
                        last = std::time::Instant::now();
                    }
                    std::thread::sleep(Duration::from_millis(80));
                    if rx.try_recv().is_ok() {
                        continue 'restart;
                    }
                }
                break;
            }
            if dirty {
                let _ = sender.try_send(Event::Indexed);
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn index_is_idempotent_and_follows_image_lifetime() {
        let mut db = Connection::open_in_memory().unwrap();
        crate::store::migrate(&mut db).unwrap();
        db.execute("INSERT INTO clips(kind,text,search,hash,thumbnail,source,created,updated,rank) VALUES('image','test','test',x'01',x'','test',0,0,1)",[]).unwrap();
        save(&mut db, 1, &[2], "wrong").unwrap();
        for _ in 0..2 {
            save(&mut db, 1, &[1], "Invoice").unwrap();
        }
        assert_eq!(
            db.query_row("SELECT search FROM clips", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "test\ninvoice"
        );
        db.execute("DELETE FROM clips", []).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM image_text", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    #[ignore = "requires an installed Windows OCR language and a generated test PNG"]
    fn native_ocr() {
        let text =
            recognize(&std::fs::read(std::env::var("CLIPDECK_OCR_FIXTURE").unwrap()).unwrap())
                .unwrap();
        assert!(text.contains("12345"), "{text}");
    }
}
