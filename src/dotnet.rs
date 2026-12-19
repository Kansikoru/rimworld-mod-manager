//! What a mod's DLL says about itself: its assembly name and the assemblies it needs.
//!
//! A .NET file lists every library it uses in its metadata (ECMA-335, partition II). Reading
//! that needs no .NET and runs nothing from the file: only tables of names are looked at.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// An assembly as its own file describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssemblyInfo {
    /// The name other assemblies refer to it by (not always the file's name).
    pub name: String,
    /// The assemblies it uses, without those in `hard`.
    pub uses: BTreeSet<String>,
    /// The assemblies its own classes are built on (a base class or an interface). Without one
    /// of them such a class can't exist, and the game leaves out the whole DLL; what is only
    /// used inside methods fails, if at all, when that method runs.
    pub hard: BTreeSet<String>,
}

/// A column of a metadata table: how wide it is depends on the sizes of the heaps and tables.
#[derive(Clone, Copy)]
enum Col {
    U16,
    U32,
    Str,
    Guid,
    Blob,
    /// An index into one table.
    Row(u8),
    /// An index into one of several tables; the number is how many low bits say which.
    Coded(u32, &'static [u8]),
}

use Col::{Blob, Coded, Guid, Row, Str, U16, U32};

/// No table: a tag of a coded index that isn't used.
const NONE: u8 = 0xFF;

const TYPE_REF: usize = 0x01;
const TYPE_DEF: usize = 0x02;
const INTERFACE_IMPL: usize = 0x09;
const TYPE_SPEC: usize = 0x1B;
const ASSEMBLY: usize = 0x20;
const ASSEMBLY_REF: usize = 0x23;

const TYPE_DEF_OR_REF: Col = Coded(2, &[0x02, 0x01, 0x1B]);
const CUSTOM_ATTRIBUTE_PARENTS: &[u8] = &[
    0x06, 0x04, 0x01, 0x02, 0x08, 0x09, 0x0A, 0x00, 0x0E, 0x17, 0x14, 0x11, 0x1A, 0x1B, 0x20, 0x23, 0x26, 0x27, 0x28,
    0x2A, 0x2C, 0x2B,
];

/// The tables up to `AssemblyRef`, the last one needed: they lie one after another, so the
/// place of each depends on the sizes of all before it.
const TABLES: [&[Col]; ASSEMBLY_REF + 1] = [
    &[U16, Str, Guid, Guid, Guid],                           // 00 Module
    &[Coded(2, &[0x00, 0x1A, 0x23, 0x01]), Str, Str],        // 01 TypeRef
    &[U32, Str, Str, TYPE_DEF_OR_REF, Row(0x04), Row(0x06)], // 02 TypeDef
    &[Row(0x04)],                                            // 03 FieldPtr
    &[U16, Str, Blob],                                       // 04 Field
    &[Row(0x06)],                                            // 05 MethodPtr
    &[U32, U16, U16, Str, Blob, Row(0x08)],                  // 06 MethodDef
    &[Row(0x08)],                                            // 07 ParamPtr
    &[U16, U16, Str],                                        // 08 Param
    &[Row(0x02), TYPE_DEF_OR_REF],                           // 09 InterfaceImpl
    &[Coded(3, &[0x02, 0x01, 0x1A, 0x06, 0x1B]), Str, Blob], // 0A MemberRef
    &[U16, Coded(2, &[0x04, 0x08, 0x17]), Blob],             // 0B Constant
    &[
        Coded(5, CUSTOM_ATTRIBUTE_PARENTS),
        Coded(3, &[NONE, NONE, 0x06, 0x0A, NONE]),
        Blob,
    ], // 0C CustomAttribute
    &[Coded(1, &[0x04, 0x08]), Blob],                        // 0D FieldMarshal
    &[U16, Coded(2, &[0x02, 0x06, 0x20]), Blob],             // 0E DeclSecurity
    &[U16, U32, Row(0x02)],                                  // 0F ClassLayout
    &[U32, Row(0x04)],                                       // 10 FieldLayout
    &[Blob],                                                 // 11 StandAloneSig
    &[Row(0x02), Row(0x14)],                                 // 12 EventMap
    &[Row(0x14)],                                            // 13 EventPtr
    &[U16, Str, TYPE_DEF_OR_REF],                            // 14 Event
    &[Row(0x02), Row(0x17)],                                 // 15 PropertyMap
    &[Row(0x17)],                                            // 16 PropertyPtr
    &[U16, Str, Blob],                                       // 17 Property
    &[U16, Row(0x06), Coded(1, &[0x14, 0x17])],              // 18 MethodSemantics
    &[Row(0x02), Coded(1, &[0x06, 0x0A]), Coded(1, &[0x06, 0x0A])], // 19 MethodImpl
    &[Str],                                                  // 1A ModuleRef
    &[Blob],                                                 // 1B TypeSpec
    &[U16, Coded(1, &[0x04, 0x06]), Str, Row(0x1A)],         // 1C ImplMap
    &[U32, Row(0x04)],                                       // 1D FieldRVA
    &[U32, U32],                                             // 1E EncLog
    &[U32],                                                  // 1F EncMap
    &[U32, U16, U16, U16, U16, U32, Blob, Str, Str],         // 20 Assembly
    &[U32],                                                  // 21 AssemblyProcessor
    &[U32, U32, U32],                                        // 22 AssemblyOS
    &[U16, U16, U16, U16, U32, Blob, Str, Str, Blob],        // 23 AssemblyRef
];

fn bytes(data: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    data.get(at..at.checked_add(len)?)
}

fn u16_at(data: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(bytes(data, at, 2)?.try_into().ok()?) as usize)
}

fn u32_at(data: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes(data, at, 4)?.try_into().ok()?) as usize)
}

/// The metadata inside the file: the CLI header points at it by its address in memory, which
/// the section table turns into a place in the file.
fn metadata(data: &[u8]) -> Option<&[u8]> {
    if bytes(data, 0, 2)? != b"MZ" {
        return None;
    }
    let pe = u32_at(data, 0x3C)?;
    if bytes(data, pe, 4)? != b"PE\0\0" {
        return None;
    }
    let sections = u16_at(data, pe + 6)?;
    let optional_size = u16_at(data, pe + 20)?;
    let optional = pe + 24;
    let directories = match u16_at(data, optional)? {
        0x10B => optional + 96,
        0x20B => optional + 112,
        _ => return None,
    };
    let table = optional + optional_size;
    let place_of = |address: usize| -> Option<usize> {
        (0..sections).find_map(|i| {
            let section = table + i * 40;
            let size = u32_at(data, section + 8)?.max(u32_at(data, section + 16)?);
            let start = u32_at(data, section + 12)?;
            let inside = address.checked_sub(start).filter(|at| *at < size)?;
            u32_at(data, section + 20)?.checked_add(inside)
        })
    };
    // Directory 14: the CLI header. A DLL without it is not a .NET one.
    let cli = u32_at(data, directories + 14 * 8).filter(|a| *a != 0)?;
    let cli = place_of(cli)?;
    let at = place_of(u32_at(data, cli + 8)?)?;
    bytes(data, at, u32_at(data, cli + 12)?)
}

/// The metadata's tables with the heaps their rows point into.
struct Tables<'a> {
    rows: [usize; 64],
    /// Where each table starts, and how long a row of it is.
    starts: [usize; ASSEMBLY_REF + 1],
    data: &'a [u8],
    strings: &'a [u8],
    blobs: &'a [u8],
    wide: [bool; 3],
}

impl<'a> Tables<'a> {
    fn read(meta: &'a [u8]) -> Option<Self> {
        if bytes(meta, 0, 4)? != b"BSJB" {
            return None;
        }
        let mut at = 16 + u32_at(meta, 12)?;
        let count = u16_at(meta, at + 2)?;
        at += 4;
        let (mut data, mut strings, mut blobs): (&[u8], &[u8], &[u8]) = (&[], &[], &[]);
        for _ in 0..count {
            let stream = bytes(meta, u32_at(meta, at)?, u32_at(meta, at + 4)?)?;
            let name = meta.get(at + 8..)?;
            let name = &name[..name.iter().take(32).position(|b| *b == 0)?];
            match name {
                b"#~" | b"#-" => data = stream,
                b"#Strings" => strings = stream,
                b"#Blob" => blobs = stream,
                _ => {}
            }
            // The name is padded with zeros to a multiple of four.
            at += 8 + (name.len() / 4 + 1) * 4;
        }
        let heaps = *data.get(6)?;
        let present = u64::from_le_bytes(bytes(data, 8, 8)?.try_into().ok()?);
        let mut rows = [0usize; 64];
        let mut at = 24;
        for (table, count) in rows.iter_mut().enumerate() {
            if present >> table & 1 == 1 {
                *count = u32_at(data, at)?;
                at += 4;
            }
        }
        // `#-` may carry four more bytes, which this bit tells of.
        if heaps & 0x40 != 0 {
            at += 4;
        }
        let mut tables = Tables {
            rows,
            starts: [0; ASSEMBLY_REF + 1],
            data,
            strings,
            blobs,
            wide: [heaps & 1 != 0, heaps & 2 != 0, heaps & 4 != 0],
        };
        for table in 0..=ASSEMBLY_REF {
            tables.starts[table] = at;
            at = at.checked_add(tables.rows[table].checked_mul(tables.row_len(table))?)?;
        }
        (at <= data.len()).then_some(tables)
    }

    fn width(&self, col: Col) -> usize {
        let by = |wide: bool| if wide { 4 } else { 2 };
        match col {
            U16 => 2,
            U32 => 4,
            Str => by(self.wide[0]),
            Guid => by(self.wide[1]),
            Blob => by(self.wide[2]),
            Row(table) => by(self.rows[table as usize] > 0xFFFF),
            Coded(bits, tables) => {
                let most = tables.iter().filter(|t| **t != NONE).map(|t| self.rows[*t as usize]);
                by(most.max().unwrap_or(0) >= 1 << (16 - bits))
            }
        }
    }

    fn row_len(&self, table: usize) -> usize {
        TABLES[table].iter().map(|c| self.width(*c)).sum()
    }

    /// A value from `table`, row `row` (counted from 1, as the file does), column `col`.
    fn value(&self, table: usize, row: usize, col: usize) -> Option<usize> {
        if row == 0 || row > self.rows[table] {
            return None;
        }
        let cols = TABLES[table];
        let before: usize = cols[..col].iter().map(|c| self.width(*c)).sum();
        let at = self.starts[table] + (row - 1) * self.row_len(table) + before;
        match self.width(cols[col]) {
            2 => u16_at(self.data, at),
            _ => u32_at(self.data, at),
        }
    }

    fn string(&self, table: usize, row: usize, col: usize) -> Option<&'a str> {
        let text = self.strings.get(self.value(table, row, col)?..)?;
        std::str::from_utf8(&text[..text.iter().position(|b| *b == 0)?]).ok()
    }

    /// The row of `AssemblyRef` a type comes from; `None` for a type of this file.
    fn assembly_of_type_ref(&self, mut row: usize) -> Option<usize> {
        // A type inside another type: the outer one knows.
        for _ in 0..16 {
            let scope = self.value(TYPE_REF, row, 0)?;
            match scope & 3 {
                2 => return Some(scope >> 2),
                3 => row = scope >> 2,
                _ => return None,
            }
        }
        None
    }

    /// The same for a `TypeDefOrRef` value. A generic type (`Base<T>`) is written as a blob.
    fn assembly_of_type(&self, coded: usize) -> Option<usize> {
        match coded & 3 {
            1 => self.assembly_of_type_ref(coded >> 2),
            2 => {
                let mut blob = self.blobs.get(self.value(TYPE_SPEC, coded >> 2, 0)?..)?;
                compressed(&mut blob)?;
                // ELEMENT_TYPE_GENERICINST, then CLASS or VALUETYPE, then the type.
                let (&[0x15, 0x11 | 0x12], rest) = blob.split_first_chunk::<2>()? else {
                    return None;
                };
                blob = rest;
                let inner = compressed(&mut blob)?;
                (inner & 3 == 1).then(|| self.assembly_of_type_ref(inner >> 2))?
            }
            _ => None,
        }
    }
}

/// A number as the blobs write it: one, two or four bytes.
fn compressed(blob: &mut &[u8]) -> Option<usize> {
    let first = *blob.first()? as usize;
    let (len, value) = match first {
        0..=0x7F => (1, first),
        0x80..=0xBF => (2, first & 0x3F),
        _ => (4, first & 0x1F),
    };
    let value = blob.get(1..len)?.iter().fold(value, |v, b| v << 8 | *b as usize);
    *blob = &blob[len..];
    Some(value)
}

/// Reads a DLL; `None` for a file that is not a .NET assembly (a native library, a damaged file).
pub fn read_assembly(data: &[u8]) -> Option<AssemblyInfo> {
    let tables = Tables::read(metadata(data)?)?;
    let name = tables.string(ASSEMBLY, 1, 7)?.to_string();
    let mut hard_rows = BTreeSet::new();
    for row in 1..=tables.rows[TYPE_DEF] {
        hard_rows.extend(tables.value(TYPE_DEF, row, 3).and_then(|t| tables.assembly_of_type(t)));
    }
    for row in 1..=tables.rows[INTERFACE_IMPL] {
        let interface = tables.value(INTERFACE_IMPL, row, 1);
        hard_rows.extend(interface.and_then(|t| tables.assembly_of_type(t)));
    }
    let mut info = AssemblyInfo {
        name,
        ..Default::default()
    };
    for row in 1..=tables.rows[ASSEMBLY_REF] {
        let Some(used) = tables.string(ASSEMBLY_REF, row, 6) else {
            continue;
        };
        let list = if hard_rows.contains(&row) {
            &mut info.hard
        } else {
            &mut info.uses
        };
        list.insert(used.to_string());
    }
    Some(info)
}

/// The classes a DLL has, as `Namespace.Name`. Those inside other classes and the compiler's own
/// (`<Module>`, `<>c`) are left out.
pub fn class_names(data: &[u8]) -> Vec<String> {
    let read = || -> Option<Vec<String>> {
        let tables = Tables::read(metadata(data)?)?;
        let mut out = Vec::new();
        for row in 1..=tables.rows[TYPE_DEF] {
            // The lowest three bits of the flags: 0 and 1 for a class of its own.
            let own = tables.value(TYPE_DEF, row, 0)? & 7 < 2;
            let (name, space) = (tables.string(TYPE_DEF, row, 1)?, tables.string(TYPE_DEF, row, 2)?);
            if own && !name.starts_with('<') {
                let dot = if space.is_empty() { "" } else { "." };
                out.push(format!("{space}{dot}{name}"));
            }
        }
        Some(out)
    };
    read().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The companion mod's own DLLs: they are in the repository, built by `companion/build.ps1`.
    #[test]
    fn reads_a_real_mod_dll() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("companion");
        let dlls: Vec<_> = walkdir::WalkDir::new(root)
            .into_iter()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("dll")))
            .collect();
        assert!(!dlls.is_empty());
        for dll in dlls {
            let data = std::fs::read(dll.path()).unwrap();
            let info = read_assembly(&data).expect("a .NET DLL");
            assert!(!info.name.is_empty());
            // Every mod is written against the game, and its classes derive from the game's.
            let all: Vec<&String> = info.hard.iter().chain(&info.uses).collect();
            assert!(all.iter().any(|a| *a == "Assembly-CSharp"), "{all:?}");
            // Each class is built on `object` at least: in System.Runtime on 1.7, mscorlib on 1.6.
            let base = ["System.Runtime", "mscorlib"];
            assert!(info.hard.iter().any(|a| base.contains(&a.as_str())), "{info:?}");
            assert!(info.hard.is_disjoint(&info.uses));
            let classes = class_names(&data);
            assert!(classes.iter().any(|c| c.ends_with(".LoadTimeReporter")), "{classes:?}");
            assert!(classes.iter().all(|c| !c.contains('<')), "{classes:?}");

            // Cut or damaged anywhere, the file gives an answer or none, and never a panic.
            for len in (0..data.len()).step_by(97) {
                let _ = read_assembly(&data[..len]);
                let _ = class_names(&data[..len]);
            }
            for at in (0..data.len()).step_by(61) {
                let mut broken = data.clone();
                broken[at] ^= 0xFF;
                let _ = read_assembly(&broken);
                let _ = class_names(&broken);
            }
        }
    }

    #[test]
    fn other_files_are_not_assemblies() {
        assert_eq!(read_assembly(b""), None);
        assert_eq!(read_assembly(b"MZ"), None);
        assert_eq!(read_assembly(&[0; 4096]), None);
        assert!(class_names(b"MZ").is_empty());
    }
}
