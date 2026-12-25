//! The field types that `parquet.thrift` gives to footers and page headers.
//!
//! The Parquet library reads a known field without looking at its stored type. Other readers skip a
//! field of the wrong type, and then a required value is missing.

use crate::thrift::{
    BINARY, BOOLEAN_FALSE, BOOLEAN_TRUE, BYTE, I16, I32, I64, Input, LIST, MAX_DEPTH, Parsed,
    STRUCT,
};

pub(crate) enum Shape {
    Bool,
    /// A number or text with this type code.
    Plain(u8),
    List(&'static Shape),
    /// Fields by id. Fields that are not listed may have any type, because readers skip them.
    Struct(&'static [(i64, Shape)]),
}

use Shape::{Bool, List, Plain, Struct};

pub(crate) const FOOTER: Shape = Struct(&[
    (1, Plain(I32)),
    (2, List(&SCHEMA_ELEMENT)),
    (3, Plain(I64)),
    (4, List(&ROW_GROUP)),
    (5, List(&KEY_VALUE)),
    (6, Plain(BINARY)),
    (7, List(&Struct(&[(1, EMPTY)]))),
]);

pub(crate) const PAGE_HEADER: Shape = Struct(&[
    (1, Plain(I32)),
    (2, Plain(I32)),
    (3, Plain(I32)),
    (4, Plain(I32)),
    // Version 1 data page.
    (
        5,
        Struct(&[
            (1, Plain(I32)),
            (2, Plain(I32)),
            (3, Plain(I32)),
            (4, Plain(I32)),
            (5, STATISTICS),
        ]),
    ),
    // Dictionary page.
    (7, Struct(&[(1, Plain(I32)), (2, Plain(I32)), (3, Bool)])),
    // Version 2 data page.
    (
        8,
        Struct(&[
            (1, Plain(I32)),
            (2, Plain(I32)),
            (3, Plain(I32)),
            (4, Plain(I32)),
            (5, Plain(I32)),
            (6, Plain(I32)),
            (7, Bool),
            (8, STATISTICS),
        ]),
    ),
]);

const EMPTY: Shape = Struct(&[]);

const KEY_VALUE: Shape = Struct(&[(1, Plain(BINARY)), (2, Plain(BINARY))]);

const SCHEMA_ELEMENT: Shape = Struct(&[
    (1, Plain(I32)),
    (2, Plain(I32)),
    (3, Plain(I32)),
    (4, Plain(BINARY)),
    (5, Plain(I32)),
    (6, Plain(I32)),
    (7, Plain(I32)),
    (8, Plain(I32)),
    (9, Plain(I32)),
    (10, LOGICAL_TYPE),
]);

/// Only the annotations that the layout uses.
const LOGICAL_TYPE: Shape = Struct(&[
    // DECIMAL
    (5, Struct(&[(1, Plain(I32)), (2, Plain(I32))])),
    // TIMESTAMP
    (
        8,
        Struct(&[
            (1, Bool),
            (2, Struct(&[(1, EMPTY), (2, EMPTY), (3, EMPTY)])),
        ]),
    ),
    // INTEGER
    (10, Struct(&[(1, Plain(BYTE)), (2, Bool)])),
]);

const ROW_GROUP: Shape = Struct(&[
    (1, List(&COLUMN_CHUNK)),
    (2, Plain(I64)),
    (3, Plain(I64)),
    (4, List(&Struct(&[(1, Plain(I32)), (2, Bool), (3, Bool)]))),
    (5, Plain(I64)),
    (6, Plain(I64)),
    (7, Plain(I16)),
]);

const COLUMN_CHUNK: Shape = Struct(&[
    (1, Plain(BINARY)),
    (2, Plain(I64)),
    (3, COLUMN_METADATA),
    (4, Plain(I64)),
    (5, Plain(I32)),
    (6, Plain(I64)),
    (7, Plain(I32)),
]);

const COLUMN_METADATA: Shape = Struct(&[
    (1, Plain(I32)),
    (2, List(&Plain(I32))),
    (3, List(&Plain(BINARY))),
    (4, Plain(I32)),
    (5, Plain(I64)),
    (6, Plain(I64)),
    (7, Plain(I64)),
    (8, List(&KEY_VALUE)),
    (9, Plain(I64)),
    (10, Plain(I64)),
    (11, Plain(I64)),
    (12, STATISTICS),
    (
        13,
        List(&Struct(&[
            (1, Plain(I32)),
            (2, Plain(I32)),
            (3, Plain(I32)),
        ])),
    ),
    (14, Plain(I64)),
    (15, Plain(I32)),
    // Sizes of variable-length data and histograms of the levels.
    (
        16,
        Struct(&[
            (1, Plain(I64)),
            (2, List(&Plain(I64))),
            (3, List(&Plain(I64))),
        ]),
    ),
]);

const STATISTICS: Shape = Struct(&[
    (1, Plain(BINARY)),
    (2, Plain(BINARY)),
    (3, Plain(I64)),
    (4, Plain(I64)),
    (5, Plain(BINARY)),
    (6, Plain(BINARY)),
    (7, Bool),
    (8, Bool),
]);

impl Shape {
    /// Checks the struct at the start of `bytes`.
    pub(crate) fn check(&self, bytes: &[u8]) -> Parsed<()> {
        self.check_value(&mut Input::new(bytes), STRUCT)
    }

    fn check_value(&self, input: &mut Input<'_>, kind: u8) -> Parsed<()> {
        let fits = match self {
            Self::Bool => matches!(kind, BOOLEAN_TRUE | BOOLEAN_FALSE),
            Self::Plain(expected) => kind == *expected,
            Self::List(_) => kind == LIST,
            Self::Struct(_) => kind == STRUCT,
        };
        if !fits {
            return Err("has a header field of the wrong type");
        }
        match self {
            Self::Bool | Self::Plain(_) => input.skip(kind, MAX_DEPTH),
            Self::List(element) => {
                let (kind, count) = input.list()?;
                (0..count).try_for_each(|_| element.check_value(input, kind))
            }
            Self::Struct(fields) => input.fields(|input, id, kind| {
                match fields.iter().find(|(known, _)| *known == id) {
                    Some((_, shape)) => shape.check_value(input, kind),
                    None => input.skip(kind, MAX_DEPTH),
                }
            }),
        }
    }
}
