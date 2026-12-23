//! Whether the files of the note store are whole.
//!
//! `rusty-leveldb` says nothing of what it cannot read: a table block whose checksum is wrong is
//! skipped, a table it cannot open hides the rest of its level, and a log ends at its first bad
//! record. The values in there are then missing, or come back in an older version. [`check`]
//! verifies every live file itself, before the database is opened, and tells which keys to
//! doubt ([`Damage`]), so that a note is never taken for whole when it may not be.
//!
//! Formats: LevelDB's `doc/table_format.md`, `doc/log_format.md` and `db/version_edit.cc`.

use std::collections::BTreeMap;

use rusty_leveldb::Options;

/// Blocks of a log or manifest file.
const LOG_BLOCK: usize = 32 * 1024;
/// Header of a log record: checksum (4), length (2), type (1).
const LOG_HEADER: usize = 7;
/// Footer of a table: two block handles, padding, magic number.
const FOOTER: usize = 48;
const TABLE_MAGIC: u64 = 0xdb47_7524_8b80_fb57;
/// After each block of a table: compression type (1), checksum (4).
const BLOCK_TRAILER: usize = 5;
/// After the user key in an internal key: sequence number and type.
const KEY_TRAILER: usize = 8;

/// CRC-32C (Castagnoli), one byte at a time.
fn crc32c(parts: &[&[u8]]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut crc = i as u32;
            let mut bit = 0;
            while bit < 8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0x82f6_3b78
                } else {
                    crc >> 1
                };
                bit += 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };
    let mut crc = !0u32;
    for byte in parts.iter().copied().flatten() {
        crc = (crc >> 8) ^ TABLE[((crc ^ u32::from(*byte)) & 0xff) as usize];
    }
    !crc
}

/// The checksum as LevelDB stores it.
fn masked(crc: u32) -> u32 {
    crc.rotate_right(15).wrapping_add(0xa282_ead8)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let raw = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(raw.try_into().ok()?))
}

/// Reads the fields of LevelDB's own encodings in turn; `None` past the end.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.take(1)?[0];
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }

    fn size(&mut self) -> Option<usize> {
        usize::try_from(self.varint()?).ok()
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = self.size()?;
        self.take(len)
    }
}

/// The user key of an internal key.
fn user_key(internal: &[u8]) -> &[u8] {
    &internal[..internal.len().saturating_sub(KEY_TRAILER)]
}

/// The keys (first and last included) that may be missing, or older than they should be.
#[derive(Debug, Clone, PartialEq, Eq)]
struct KeyRange {
    first: Vec<u8>,
    last: Vec<u8>,
}

/// What cannot be trusted in a store that opens all the same.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Damage(Vec<KeyRange>);

impl Damage {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether the value of `key` may be missing or out of date.
    pub(crate) fn covers(&self, key: &[u8]) -> bool {
        self.0
            .iter()
            .any(|range| range.first.as_slice() <= key && key <= range.last.as_slice())
    }
}

/// A live table, as the manifest describes it.
struct LiveTable {
    smallest: Vec<u8>,
    largest: Vec<u8>,
}

/// What the manifest says is live.
#[derive(Default)]
struct Manifest {
    tables: BTreeMap<u64, LiveTable>,
    log_number: u64,
    previous_log: u64,
}

impl Manifest {
    /// Applies one edit; `None` when it is malformed.
    fn apply(&mut self, record: &[u8]) -> Option<()> {
        let mut fields = Fields(record);
        let mut added = Vec::new();
        while !fields.0.is_empty() {
            match fields.varint()? {
                // The comparator's name.
                1 => {
                    fields.bytes()?;
                }
                2 => self.log_number = fields.varint()?,
                // The next file number, the last sequence number.
                3 | 4 => {
                    fields.varint()?;
                }
                // Where the next compaction of a level starts.
                5 => {
                    fields.varint()?;
                    fields.bytes()?;
                }
                6 => {
                    fields.varint()?;
                    self.tables.remove(&fields.varint()?);
                }
                7 => {
                    let _level = fields.varint()?;
                    let number = fields.varint()?;
                    let _size = fields.varint()?;
                    let table = LiveTable {
                        smallest: user_key(fields.bytes()?).to_vec(),
                        largest: user_key(fields.bytes()?).to_vec(),
                    };
                    added.push((number, table));
                }
                9 => self.previous_log = fields.varint()?,
                _ => return None,
            }
        }
        // A table moved to another level is deleted and added by the same edit.
        self.tables.extend(added);
        Some(())
    }
}

/// The type and the data of the log record at the start of `bytes`, if it is whole.
fn log_record(bytes: &[u8]) -> Option<(u8, &[u8])> {
    let header = bytes.get(..LOG_HEADER)?;
    let kind = header[6];
    let length = usize::from(u16::from_le_bytes([header[4], header[5]]));
    let data = bytes.get(LOG_HEADER..LOG_HEADER + length)?;
    let intact =
        (1..=4).contains(&kind) && u32_at(header, 0) == Some(masked(crc32c(&[&[kind], data])));
    intact.then_some((kind, data))
}

/// The records of a log or manifest file; an error says which part is damaged. A last record cut
/// short, by the end of the file or by zeros up to it, is what a program killed while writing or a
/// power cut leaves: LevelDB ignores it, and so does this.
fn log_records(name: &str, bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    let damaged = |at: usize| format!("{name} is damaged at byte {at}");
    let mut records = Vec::new();
    let mut record: Option<Vec<u8>> = None;
    let mut at = 0;
    loop {
        let left_in_block = LOG_BLOCK - at % LOG_BLOCK;
        if left_in_block < LOG_HEADER {
            at += left_in_block;
            continue;
        }
        let rest = bytes.get(at..).unwrap_or_default();
        let in_block = &rest[..rest.len().min(left_in_block)];
        let Some((kind, data)) = log_record(in_block) else {
            // What was written: the rest is zeros, room for what never was.
            let end = rest.iter().rposition(|byte| *byte != 0);
            let written = &rest[..end.map_or(0, |last| last + 1)];
            // The last thing written, and not to its end, unless something whole comes after it.
            let cut_short = (written.len() < LOG_HEADER
                || LOG_HEADER + usize::from(u16::from_le_bytes([written[4], written[5]]))
                    > written.len())
                && (1..written.len()).all(|after| log_record(&rest[after..]).is_none());
            return if cut_short {
                Ok(records)
            } else {
                Err(damaged(at))
            };
        };
        // 1: whole record; 2, 3, 4: its first, middle and last fragments.
        match (kind, record.take()) {
            (1, None) => records.push(data.to_vec()),
            (2, None) => record = Some(data.to_vec()),
            (3, Some(mut start)) => {
                start.extend_from_slice(data);
                record = Some(start);
            }
            (4, Some(mut start)) => {
                start.extend_from_slice(data);
                records.push(start);
            }
            _ => return Err(damaged(at)),
        }
        at += LOG_HEADER + data.len();
    }
}

/// The content of the block of `table` at `offset`, as stored, and its compression type; `None`
/// when it is out of the file or its checksum is wrong.
fn block(table: &[u8], offset: usize, size: usize) -> Option<(&[u8], u8)> {
    let end = offset.checked_add(size)?;
    let data = table.get(offset..end)?;
    let trailer = table.get(end..end.checked_add(BLOCK_TRAILER)?)?;
    let intact = u32_at(trailer, 1) == Some(masked(crc32c(&[data, &trailer[..1]])));
    intact.then_some((data, trailer[0]))
}

/// Where a block of a table is: its offset and its size.
type Handle = (usize, usize);

/// The blocks that the footer of `table` names: the index of the other information (the filter)
/// and the index of the data. `None` when the footer is damaged.
fn indexes(table: &[u8]) -> Option<[Handle; 2]> {
    let footer = &table[table.len().checked_sub(FOOTER)?..];
    if u64::from_le_bytes(footer[FOOTER - 8..].try_into().ok()?) != TABLE_MAGIC {
        return None;
    }
    let mut fields = Fields(footer);
    let mut handle = || Some((fields.size()?, fields.size()?));
    Some([handle()?, handle()?])
}

/// The entries of an index of `table`: a key, and the block it names. `None` when the index is
/// damaged.
fn index_entries(table: &[u8], (offset, size): Handle) -> Option<Vec<(Vec<u8>, Handle)>> {
    let (stored, compression) = block(table, offset, size)?;
    let index = Options::default()
        .compressor_list
        .get(compression)
        .ok()?
        .decode(stored.to_vec())
        .ok()?;
    // The entries end where the list of restart points starts.
    let restarts = u32_at(&index, index.len().checked_sub(4)?)? as usize;
    let end = index
        .len()
        .checked_sub(restarts.checked_add(1)?.checked_mul(4)?)?;
    let mut fields = Fields(&index[..end]);
    let mut key: Vec<u8> = Vec::new();
    let mut entries = Vec::new();
    while !fields.0.is_empty() {
        let (shared, own, value) = (fields.size()?, fields.size()?, fields.size()?);
        if shared > key.len() {
            return None;
        }
        key.truncate(shared);
        key.extend_from_slice(fields.take(own)?);
        let mut handle = Fields(fields.take(value)?);
        entries.push((key.clone(), (handle.size()?, handle.size()?)));
    }
    Some(entries)
}

/// The key ranges of the damaged blocks of `table`, which may go past its own keys; `None` when
/// nothing in it can be found.
fn damaged_blocks(table: &[u8]) -> Option<Vec<KeyRange>> {
    let [about, data] = indexes(table)?;
    // A damaged filter hides the whole table from `rusty-leveldb`.
    for (_, (offset, size)) in index_entries(table, about)? {
        if size > 0 {
            block(table, offset, size)?;
        }
    }
    let mut damaged = Vec::new();
    // Each block of data is named by a key between its last one and the next block's first.
    let mut first = Vec::new();
    for (key, (offset, size)) in index_entries(table, data)? {
        let last = user_key(&key).to_vec();
        if block(table, offset, size).is_none() {
            damaged.push(KeyRange {
                first,
                last: last.clone(),
            });
        }
        // The key right after: that name may be the last key itself, of a block that is healthy.
        first = last;
        first.push(0);
    }
    Some(damaged)
}

/// Verifies the live files of the store among `files` (name, content). An error when what is
/// lost can be anywhere: the manifest, a log. The rest of the damage is told by keys.
pub(crate) fn check(files: &[(String, Vec<u8>)]) -> Result<Damage, String> {
    let find = |name: &str| {
        files
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, bytes)| bytes.as_slice())
    };
    let current = find("CURRENT").ok_or("CURRENT is missing")?;
    let manifest_name = std::str::from_utf8(current)
        .map_err(|_| "CURRENT is damaged")?
        .trim_end();
    let bytes = find(manifest_name).ok_or("the manifest named by CURRENT is missing")?;
    let mut manifest = Manifest::default();
    for record in log_records(manifest_name, bytes)? {
        manifest
            .apply(&record)
            .ok_or_else(|| format!("{manifest_name} is malformed"))?;
    }

    // The logs LevelDB replays at the next start: the changes not yet in a table. There is
    // always one, empty if need be.
    let mut logs = 0;
    for (name, bytes) in files {
        let number = name
            .strip_suffix(".log")
            .and_then(|number| number.parse::<u64>().ok());
        if number.is_some_and(|n| n >= manifest.log_number || n == manifest.previous_log) {
            log_records(name, bytes)?;
            logs += 1;
        }
    }
    if logs == 0 {
        return Err(format!("{:06}.log is missing", manifest.log_number));
    }

    let mut damage = Damage::default();
    for (number, table) in manifest.tables {
        match find(&format!("{number:06}.ldb")).and_then(damaged_blocks) {
            Some(ranges) => damage.0.extend(ranges.into_iter().map(|range| KeyRange {
                first: range.first.max(table.smallest.clone()),
                last: range.last.min(table.largest.clone()),
            })),
            // Missing, or nothing in it can be found.
            None => damage.0.push(KeyRange {
                first: table.smallest,
                last: table.largest,
            }),
        }
    }
    Ok(damage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_are_leveldbs() {
        // The test vectors of LevelDB's `util/crc32c_test.cc`.
        assert_eq!(crc32c(&[&[0u8; 32]]), 0x8a91_36aa);
        assert_eq!(crc32c(&[&[0xffu8; 32]]), 0x62a8_ab43);
        assert_eq!(crc32c(&[b"hello ", b"world"]), crc32c(&[b"hello world"]));
    }

    fn fragment(kind: u8, data: &[u8]) -> Vec<u8> {
        let mut bytes = masked(crc32c(&[&[kind], data])).to_le_bytes().to_vec();
        bytes.extend_from_slice(&(data.len() as u16).to_le_bytes());
        bytes.push(kind);
        bytes.extend_from_slice(data);
        bytes
    }

    #[test]
    fn a_log_is_read_up_to_what_a_killed_program_left() {
        let whole = [
            fragment(1, b"one"),
            fragment(2, b"tw"),
            fragment(4, b"o"),
            fragment(1, b"three"),
        ]
        .concat();
        let read = log_records("x.log", &whole).unwrap();
        assert_eq!(read, [&b"one"[..], b"two", b"three"]);
        assert_eq!(log_records("x.log", &[]).unwrap(), Vec::<Vec<u8>>::new());
        // Cut in the last record: the records before it.
        for cut in 1..12 {
            let read = log_records("x.log", &whole[..whole.len() - cut]).unwrap();
            assert_eq!(read, [&b"one"[..], b"two"], "cut by {cut}");
        }
        // Zeros after the last record.
        let padded = [whole.clone(), vec![0; 40]].concat();
        assert_eq!(log_records("x.log", &padded).unwrap().len(), 3);
        // A changed byte in a record that others follow, or in the data of the last one.
        for at in (0..whole.len() - 12).chain(whole.len() - 5..whole.len()) {
            let mut damaged = whole.clone();
            damaged[at] ^= 0x40;
            assert!(log_records("x.log", &damaged).is_err(), "byte {at}");
        }
    }

    /// A power cut: the file has its new length, but the end of the last record was not written.
    #[test]
    fn a_log_cut_in_zeros_is_read_up_to_the_cut() {
        let whole = [fragment(1, b"one"), fragment(1, &[9; 300])].concat();
        let start = LOG_HEADER + 3;
        for cut in start..whole.len() {
            for more in [0, 40, 2 * LOG_BLOCK] {
                let mut bytes = whole.clone();
                bytes[cut..].fill(0);
                bytes.resize(whole.len() + more, 0);
                let read = log_records("x.log", &bytes);
                assert_eq!(read, Ok(vec![b"one".to_vec()]), "cut at {cut}, {more} more");
            }
        }
        // Not the end of what was written: a whole record comes after the damaged one.
        let mut bytes = whole.clone();
        bytes[start + 100..].fill(0);
        bytes.extend(fragment(1, b"three"));
        bytes.extend([0; 40]);
        assert!(log_records("x.log", &bytes).is_err());
        // Nor a cut: the record was written to its end.
        let mut bytes = [whole, vec![0; 40]].concat();
        bytes[start + 100] ^= 0x40;
        assert!(log_records("x.log", &bytes).is_err());
    }

    /// A table as LevelDB writes it, without compression: its blocks, each with the key that names
    /// it in the index. Returns the offset of each block too.
    fn table(blocks: &[(&[&str], &str)]) -> (Vec<u8>, Vec<usize>) {
        fn varint(mut value: usize) -> Vec<u8> {
            let mut bytes = Vec::new();
            while value >= 0x80 {
                bytes.push(value as u8 | 0x80);
                value >>= 7;
            }
            bytes.push(value as u8);
            bytes
        }
        fn put(file: &mut Vec<u8>, entries: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
            let mut block = Vec::new();
            for (key, value) in entries {
                block.extend([varint(0), varint(key.len()), varint(value.len())].concat());
                block.extend([key.as_slice(), value].concat());
            }
            // One restart point, at the start (every key is whole).
            block.extend([0, 0, 0, 0, 1, 0, 0, 0]);
            let handle = [varint(file.len()), varint(block.len())].concat();
            let checksum = masked(crc32c(&[&block, &[0]]));
            file.extend([block, vec![0], checksum.to_le_bytes().to_vec()].concat());
            handle
        }
        let mut file = Vec::new();
        let mut offsets = Vec::new();
        let mut index = Vec::new();
        for (keys, name) in blocks {
            let entries: Vec<_> = keys.iter().map(|k| (internal(k), b"v".to_vec())).collect();
            offsets.push(file.len());
            index.push((internal(name), put(&mut file, &entries)));
        }
        let mut footer = put(&mut file, &[]);
        footer.extend(put(&mut file, &index));
        footer.resize(FOOTER - 8, 0);
        file.extend(footer);
        file.extend(TABLE_MAGIC.to_le_bytes());
        (file, offsets)
    }

    fn internal(key: &str) -> Vec<u8> {
        [key.as_bytes(), &[1, 1, 0, 0, 0, 0, 0, 0]].concat()
    }

    /// A damaged block of a table says nothing of the notes in the other tables: LevelDB names the
    /// first block of a table from nothing, and its last one by a key past the end.
    #[test]
    fn damage_stays_within_its_table() {
        let field = |bytes: &[u8]| [&[bytes.len() as u8], bytes].concat();
        let new_file = |number: u8, smallest: &str, largest: &str| {
            [
                vec![7, 2, number, 100],
                field(&internal(smallest)),
                field(&internal(largest)),
            ]
            .concat()
        };
        let edit = [
            vec![2, 9],
            new_file(4, "aa", "ab"),
            new_file(5, "ba", "cb"),
            new_file(6, "cz", "da"),
        ]
        .concat();
        let (before, _) = table(&[(&["aa", "ab"], "b")]);
        let (after, _) = table(&[(&["cz", "da"], "e")]);
        let (damaged, offsets) = table(&[(&["ba", "bb"], "c"), (&["ca", "cb"], "d")]);
        let covered = |block: Option<usize>| {
            let mut damaged = damaged.clone();
            if let Some(block) = block {
                damaged[offsets[block] + 4] ^= 0x40;
            }
            let files = [
                ("CURRENT".to_owned(), b"MANIFEST-000001\n".to_vec()),
                ("MANIFEST-000001".to_owned(), fragment(1, &edit)),
                ("000009.log".to_owned(), Vec::new()),
                ("000004.ldb".to_owned(), before.clone()),
                ("000005.ldb".to_owned(), damaged),
                ("000006.ldb".to_owned(), after.clone()),
            ];
            let damage = check(&files).unwrap();
            let keys = ["aa", "ab", "ba", "bb", "ca", "cb", "cz", "da"];
            keys.into_iter()
                .filter(|key| damage.covers(key.as_bytes()))
                .collect::<Vec<_>>()
        };
        assert_eq!(covered(None), Vec::<&str>::new());
        assert_eq!(covered(Some(0)), ["ba", "bb"]);
        assert_eq!(covered(Some(1)), ["ca", "cb"]);
    }

    #[test]
    fn a_block_named_by_its_last_key_keeps_it() {
        let (mut bytes, offsets) = table(&[(&["ba", "bb"], "bb"), (&["bc", "bd"], "bd")]);
        bytes[offsets[1] + 4] ^= 0x40;
        let damage = Damage(damaged_blocks(&bytes).unwrap());
        let covered = |key: &str| damage.covers(key.as_bytes());
        assert_eq!(
            ["ba", "bb", "bc", "bd"].map(covered),
            [false, false, true, true]
        );
    }

    #[test]
    fn a_log_goes_on_in_the_next_block() {
        // The first record leaves 3 bytes in its block: too few for a header.
        let first = vec![7u8; LOG_BLOCK - 2 * LOG_HEADER - 10 - 3];
        let bytes = [
            fragment(1, &first),
            fragment(1, &[1; 10]),
            vec![0; 3],
            fragment(1, b"next"),
        ]
        .concat();
        let read = log_records("x.log", &bytes).unwrap();
        assert_eq!(read.len(), 3);
        assert_eq!(read[2], b"next");
    }

    #[test]
    fn a_damaged_range_covers_its_ends() {
        let damage = Damage(vec![KeyRange {
            first: b"b".to_vec(),
            last: b"d".to_vec(),
        }]);
        assert!(!damage.is_empty());
        for (key, covered) in [
            ("a", false),
            ("b", true),
            ("cc", true),
            ("d", true),
            ("da", false),
        ] {
            assert_eq!(damage.covers(key.as_bytes()), covered, "{key}");
        }
        assert!(!Damage::default().covers(b"b"));
    }
}
