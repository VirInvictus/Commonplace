//! One way in from Simplenote: its export archive, or the JSON inside
//! it (formats §2). Seven fields are read and the rest is dropped, as
//! Simplenote's own importer does.

use std::io::Read as _;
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
    let file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err("It is larger than 512 MiB.".into());
    }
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
    let short = |at: usize| Some(u16::from_le_bytes(zip.get(at..at + 2)?.try_into().ok()?));
    let long = |at: usize| Some(u32::from_le_bytes(zip.get(at..at + 4)?.try_into().ok()?) as usize);
    let end = (0..=zip.len().checked_sub(22)?)
        .rev()
        .take(66_000)
        .find(|&at| zip[at..].starts_with(b"PK\x05\x06"))?;
    let mut at = long(end + 16)?;
    for _ in 0..short(end + 10)? {
        if !zip.get(at..)?.starts_with(b"PK\x01\x02") {
            return None;
        }
        let (packed, size) = (long(at + 20)?, long(at + 24)?);
        let (name, extra, comment) = (short(at + 28)?, short(at + 30)?, short(at + 32)?);
        let named = zip.get(at + 46..at + 46 + usize::from(name))?;
        if named != wanted.as_bytes() {
            at += 46 + usize::from(name) + usize::from(extra) + usize::from(comment);
            continue;
        }
        let local = long(at + 42)?;
        let start = local + 30 + usize::from(short(local + 26)?) + usize::from(short(local + 28)?);
        let data = zip.get(start..start.checked_add(packed)?)?;
        return match short(at + 10)? {
            0 => Some(data.to_vec()),
            8 if size as u64 <= LIMIT => inflate(data, size),
            _ => None,
        };
    }
    None
}

fn inflate(data: &[u8], size: usize) -> Option<Vec<u8>> {
    let source = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(data));
    let raw = gio::ZlibDecompressor::new(gio::ZlibCompressorFormat::Raw);
    let stream = gio::ConverterInputStream::new(&source, &raw);
    let mut out = vec![0; size];
    let (read, error) = stream.read_all(&mut out, gio::Cancellable::NONE).ok()?;
    (read == size && error.is_none()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
