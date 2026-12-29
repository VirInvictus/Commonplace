//! One way in from Simplenote: its export archive, or the JSON inside
//! it (formats §2). Seven fields are read and the rest is dropped, as
//! Simplenote's own importer does.

use std::path::Path;

use commonplace_core::tags::edit_tags;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use serde_json::Value;

/// Refuse anything that would not fit in memory comfortably.
const LIMIT: u64 = 512 * 1024 * 1024;
const NOTES: &str = "source/notes.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The whole note, tags included.
    pub text: String,
    pub markdown: bool,
    pub pinned: bool,
    /// Seconds since 1970.
    pub modified: Option<i64>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Archive {
    pub notes: Vec<Entry>,
    /// Notes in Simplenote's trash, which stay there.
    pub trashed: usize,
}

pub fn read(path: &Path) -> Result<Archive, String> {
    let (mut bytes, _) =
        crate::files::read_regular(path, LIMIT).map_err(|error| error.to_string())?;
    if bytes.starts_with(b"PK") {
        bytes = unzip(&bytes, NOTES)?;
    }
    parse(&bytes)
}

fn parse(json: &[u8]) -> Result<Archive, String> {
    let json: Value = serde_json::from_slice(json.strip_prefix(b"\xef\xbb\xbf").unwrap_or(json))
        .map_err(|_| "It is not a Simplenote export.".to_owned())?;
    // Older exports are one list, with a mark on each deleted note.
    let (living, trashed) = match &json {
        Value::Array(notes) => (notes.as_slice(), 0),
        Value::Object(_) => {
            let list = |key: &str| json.get(key).and_then(Value::as_array);
            let Some(living) = list("activeNotes") else {
                return Err("It is not a Simplenote export.".into());
            };
            (living.as_slice(), list("trashedNotes").map_or(0, Vec::len))
        }
        _ => return Err("It is not a Simplenote export.".into()),
    };
    let mut archive = Archive {
        notes: Vec::with_capacity(living.len()),
        trashed,
    };
    for note in living {
        let flag = |key: &str| match note.get(key) {
            Some(Value::Bool(on)) => *on,
            Some(Value::Number(number)) => number.as_f64() != Some(0.0),
            _ => note
                .get("systemTags")
                .and_then(Value::as_array)
                .is_some_and(|tags| tags.iter().any(|tag| tag == key)),
        };
        if flag("deleted") {
            archive.trashed += 1;
            continue;
        }
        let Some(content) = note.get("content").and_then(Value::as_str) else {
            continue;
        };
        if content.trim().is_empty() {
            continue;
        }
        let tags: Vec<String> = note
            .get("tags")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|tag| {
                tag.chars()
                    .filter(|ch| *ch != ',' && !ch.is_whitespace())
                    .collect()
            })
            .filter(|tag: &String| !tag.is_empty())
            .collect();
        let date = |key: &str| note.get(key).and_then(seconds);
        archive.notes.push(Entry {
            text: edit_tags(&content.replace("\r\n", "\n"), &tags, &[]),
            markdown: flag("markdown"),
            pinned: flag("pinned"),
            modified: date("lastModified")
                .or_else(|| date("modificationDate"))
                .or_else(|| date("creationDate")),
        });
    }
    Ok(archive)
}

/// A date as Simplenote writes it now, or as it used to.
fn seconds(date: &Value) -> Option<i64> {
    match date {
        Value::Number(number) => number.as_f64().map(|seconds| seconds as i64),
        Value::String(text) => glib::DateTime::from_iso8601(text, None)
            .ok()
            .map(|date| date.to_unix()),
        _ => None,
    }
    .filter(|seconds| *seconds > 0)
}

/// One file out of a zip archive, by the directory at its end.
fn unzip(zip: &[u8], wanted: &str) -> Result<Vec<u8>, String> {
    find(zip, wanted).ok_or_else(|| format!("It has no {wanted}, so it is not from Simplenote."))
}

fn find(zip: &[u8], wanted: &str) -> Option<Vec<u8>> {
    let short = |bytes: &[u8], at: usize| {
        Some(usize::from(u16::from_le_bytes(
            bytes.get(at..at + 2)?.try_into().ok()?,
        )))
    };
    let long = |bytes: &[u8], at: usize| {
        usize::try_from(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)).ok()
    };
    let end = (0..=zip.len().checked_sub(22)?)
        .rev()
        .take(66_000)
        .filter_map(|at| zip.get(at..))
        .find(|bytes| bytes.starts_with(b"PK\x05\x06"))?;
    let mut directory = zip.get(long(end, 16)?..)?;
    for _ in 0..short(end, 10)? {
        if !directory.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (packed, size) = (long(directory, 20)?, long(directory, 24)?);
        let (name, extra, comment) = (
            short(directory, 28)?,
            short(directory, 30)?,
            short(directory, 32)?,
        );
        if directory.get(46..46 + name)? != wanted.as_bytes() {
            directory = directory.get(46 + name + extra + comment..)?;
            continue;
        }
        let local = zip.get(long(directory, 42)?..)?;
        if !local.starts_with(b"PK\x03\x04") || size as u64 > LIMIT {
            return None;
        }
        let start = 30 + short(local, 26)? + short(local, 28)?;
        let data = local.get(start..)?.get(..packed)?;
        return match short(directory, 10)? {
            0 if packed == size => Some(data.to_vec()),
            8 => inflate(data, size),
            _ => None,
        };
    }
    None
}

fn inflate(data: &[u8], size: usize) -> Option<Vec<u8>> {
    let source = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(data));
    let raw = gio::ZlibDecompressor::new(gio::ZlibCompressorFormat::Raw);
    let stream = gio::ConverterInputStream::new(&source, &raw);
    let mut out = Vec::new();
    let mut chunk = [0; 32 * 1024];
    loop {
        let read = stream.read(&mut chunk, gio::Cancellable::NONE).ok()?;
        if read == 0 {
            return (out.len() == size).then_some(out);
        }
        if read > size - out.len() {
            return None;
        }
        out.extend_from_slice(&chunk[..read]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_entries_need_a_local_header_and_the_actual_inflated_size() {
        let mut archive = zip(&[(NOTES, EXPORT.as_bytes(), true)]);
        archive[0] = b'X';
        assert!(unzip(&archive, NOTES).is_err());

        let mut archive = zip(&[(NOTES, EXPORT.as_bytes(), true)]);
        let directory = archive
            .windows(4)
            .position(|bytes| bytes == b"PK\x01\x02")
            .unwrap();
        let declared_size = (EXPORT.len() as u32 + 1).to_le_bytes();
        archive[directory + 24..directory + 28].copy_from_slice(&declared_size);
        assert!(unzip(&archive, NOTES).is_err());
    }

    const EXPORT: &str = r#"{
      "activeNotes": [
        {"id": "1", "content": "Garden\r\nplant beans", "creationDate": "2016-11-18T23:28:42.957Z",
         "lastModified": "2016-11-18T23:28:50.000Z", "pinned": true, "markdown": true,
         "tags": ["home", "to do", "a,b", " "], "publicURL": "http://simp.ly/p/x",
         "collaboratorEmails": ["a@example.org"]},
        {"id": "2", "content": "Plain", "creationDate": "2017-01-02T00:00:00.000Z"},
        {"id": "3", "content": "  \n"}
      ],
      "trashedNotes": [{"id": "4", "content": "Gone"}]
    }"#;

    #[test]
    fn the_current_export_keeps_text_tags_dates_and_marks() {
        let archive = parse(EXPORT.as_bytes()).unwrap();
        assert_eq!(archive.trashed, 1);
        let [garden, plain] = &archive.notes[..] else {
            panic!("{archive:?}")
        };
        assert!(
            garden.text.ends_with("Garden\nplant beans"),
            "{}",
            garden.text
        );
        assert_eq!(
            commonplace_core::metadata::parse_metadata(&garden.text)
                .metadata
                .tags(),
            ["home", "todo", "ab"]
        );
        assert!(garden.markdown && garden.pinned);
        assert_eq!(garden.modified, Some(1_479_511_730));
        assert_eq!(plain.text, "Plain");
        assert!(!plain.markdown && !plain.pinned);
        assert_eq!(plain.modified, Some(1_483_315_200));
    }

    #[test]
    fn the_older_list_of_records_is_read_too() {
        let archive = parse(
            br#"[{"content": "Old", "modificationDate": 1479511730.5, "deleted": 0,
                  "systemTags": ["markdown", "pinned"], "tags": []},
                 {"content": "Gone", "deleted": 1}, {"content": "Gone too", "deleted": true}]"#,
        )
        .unwrap();
        assert_eq!(archive.trashed, 2);
        assert_eq!(
            archive.notes,
            [Entry {
                text: "Old".into(),
                markdown: true,
                pinned: true,
                modified: Some(1_479_511_730),
            }]
        );
        for other in ["", "{}", "3", "{\"activeNotes\": 1}", "PK"] {
            assert!(parse(other.as_bytes()).is_err(), "{other}");
        }
    }

    /// A zip file with these entries, packed or stored.
    fn zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let (mut out, mut directory) = (Vec::new(), Vec::new());
        for (name, data, pack) in entries {
            let packed = if *pack {
                let sink = gio::MemoryOutputStream::new_resizable();
                let raw = gio::ZlibCompressor::new(gio::ZlibCompressorFormat::Raw, -1);
                let stream = gio::ConverterOutputStream::new(&sink, &raw);
                stream.write_all(data, gio::Cancellable::NONE).unwrap();
                stream.close(gio::Cancellable::NONE).unwrap();
                sink.steal_as_bytes().to_vec()
            } else {
                data.to_vec()
            };
            let mut shape = Vec::new();
            shape.extend(if *pack { 8u16 } else { 0 }.to_le_bytes());
            shape.extend([0; 8]);
            shape.extend((packed.len() as u32).to_le_bytes());
            shape.extend((data.len() as u32).to_le_bytes());
            shape.extend((name.len() as u16).to_le_bytes());
            shape.extend([0; 2]);
            let start = out.len() as u32;
            out.extend(b"PK\x03\x04\x14\0\0\0");
            out.extend(&shape);
            out.extend(name.as_bytes());
            out.extend(&packed);
            directory.extend(b"PK\x01\x02\x14\0\x14\0\0\0");
            directory.extend(&shape);
            directory.extend([0; 10]);
            directory.extend(start.to_le_bytes());
            directory.extend(name.as_bytes());
        }
        let start = out.len() as u32;
        let count = entries.len() as u16;
        out.extend(&directory);
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend(count.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend((directory.len() as u32).to_le_bytes());
        out.extend(start.to_le_bytes());
        out.extend([0; 2]);
        out
    }

    #[test]
    fn the_notes_are_found_inside_the_zip() {
        for pack in [true, false] {
            let file = zip(&[
                ("Garden.txt", b"Garden", pack),
                (NOTES, EXPORT.as_bytes(), pack),
            ]);
            assert_eq!(unzip(&file, NOTES).unwrap(), EXPORT.as_bytes());
            // Cut short anywhere, it is refused and never read past.
            for end in 0..file.len() {
                assert!(unzip(&file[..end], NOTES).is_err());
            }
        }
        assert!(unzip(&zip(&[("a.txt", b"a", true)]), NOTES).is_err());
    }
}
