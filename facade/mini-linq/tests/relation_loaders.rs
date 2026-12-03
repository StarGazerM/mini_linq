//! A loader is derived from authored tokens, including custom owned columns.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use cq_load::CsvOptions;

struct File(PathBuf);
impl File {
    fn new(contents: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "mini-linq-load-{}-{}.csv",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&path, contents).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[allow(unused_imports)]
mod authored {
    ::mini_linq::workload_query! {
        struct Loading;
        relation Reading(id: i64, label: String, amount: i32);
        relation answer(id: i64, label: String, amount: i32);
        answer(id, label, amount) :- Reading(id, label, amount);
    }
}

mod loaders {
    cq_load::relation_loaders! {
        relation Reading(id: i64, label: String, amount: i32);
    }
}

#[test]
fn loader_key_contracts_follow_field_traits_not_type_spelling() {
    use cq_load::{Relation, set_manifest::KeyEncoding};
    assert_eq!(
        <loaders::__MiniLinqLoadReading<i64, String, i32> as Relation>::KEY_COLUMNS,
        &[
            ("id", Some(KeyEncoding::Integer)),
            ("label", Some(KeyEncoding::String)),
            ("amount", Some(KeyEncoding::Integer)),
        ]
    );
    #[derive(PartialEq, Eq, PartialOrd, Ord)]
    struct Collapsed;
    impl cq_load::Load for Collapsed {
        fn load(_: &str) -> Result<Self, String> { Ok(Self) }
    }
    assert_eq!(
        <loaders::__MiniLinqLoadReading<Collapsed, String, i32> as Relation>::KEY_COLUMNS[0],
        ("id", None)
    );
    type Code = cq_load::StringCode;
    cq_load::interned_relation_loaders! {
        relation Encoded(id: i64, label: Code);
    }
    assert_eq!(
        <__MiniLinqLoadEncoded<i64, Code> as cq_load::InternedRelation>::KEY_COLUMNS,
        &[("id", Some(KeyEncoding::Integer)), ("label", Some(KeyEncoding::String))]
    );
}

#[test]
fn one_authored_callback_loads_full_row_sets_for_every_prefix() {
    let file = File::new("1,a,10\n1,a,10\n1,b,20\n2,c,30\n");
    let options = CsvOptions {
        batch_size: 2,
        ..CsvOptions::default()
    };
    let expected = vec![
        (1, "a".into(), 10),
        (1, "b".into(), 20),
        (2, "c".into(), 30),
    ];
    assert_eq!(
        loaders::ReadingLoader::csv(file.path(), options).unwrap(),
        expected
    );
    assert_eq!(
        loaders::ReadingLoader::csv_batches(file.path(), options)
            .unwrap()
            .map(|batch| batch.unwrap().len())
            .collect::<Vec<_>>(),
        [2, 2]
    );
    let zero = loaders::ReadingLoader::csv_hash::<0>(file.path(), options).unwrap();
    assert_eq!(zero[&()], expected);
    let one = loaders::ReadingLoader::csv_hash::<1>(file.path(), options).unwrap();
    assert_eq!(
        one[&(1,)],
        [("a".into(), 10), ("b".into(), 20)]
    );
    let two = loaders::ReadingLoader::csv_hash::<2>(file.path(), options).unwrap();
    assert_eq!(two[&(1, "a".into())], [(10,)]);
    let full = loaders::ReadingLoader::csv_hash::<3>(file.path(), options).unwrap();
    assert_eq!(full[&(1, "a".into(), 10)], [()]);
    assert_eq!(
        loaders::ReadingLoader::csv_btree::<0>(file.path(), options)
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        zero.into_iter().collect::<Vec<_>>()
    );
    assert_eq!(
        loaders::ReadingLoader::csv_btree::<1>(file.path(), options).unwrap(),
        one.into_iter().collect()
    );
    assert_eq!(
        loaders::ReadingLoader::csv_btree::<2>(file.path(), options).unwrap(),
        two.into_iter().collect()
    );
    assert_eq!(
        loaders::ReadingLoader::csv_btree::<3>(file.path(), options).unwrap(),
        full.into_iter().collect()
    );
    assert!(!authored::SOURCE.is_empty());
    assert!(authored::RUST_PATH.ends_with("relation_loaders.rs"));
    assert_eq!(authored::module().unwrap().inputs().count(), 1);
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct OwnedUserType(String);
impl cq_load::Load for OwnedUserType {
    fn load(value: &str) -> Result<Self, String> {
        Ok(Self(
            value.strip_prefix('@').ok_or("expected @ prefix")?.into(),
        ))
    }
}

mod payload {
    use super::OwnedUserType;
    ::cq_load::relation_loaders! {
        relation Sample(key: i64, reading: f64, annotation: OwnedUserType);
    }
}

#[test]
fn raw_batch_decoding_does_not_require_relational_equality_or_order() {
    let file = File::new("annotation|reading|key\n@first|NaN|42\n@second|1.5|42\n");
    let options = CsvOptions {
        headers: true,
        delimiter: b'|',
        batch_size: 1,
        ..CsvOptions::default()
    };
    let rows: Vec<_> = payload::SampleLoader::csv_batches(file.path(), options)
        .unwrap()
        .flat_map(|batch| batch.unwrap())
        .collect();
    assert!(rows[0].1.is_nan());
    assert_eq!(rows[1], (42, 1.5, OwnedUserType("second".into())));
}

mod interned {
    use super::OwnedUserType;
    use cq_load::StringCode;

    // Alias spelling deliberately differs from StringCode: dispatch must use
    // trait implementations, not inspect authored Rust type names.
    type Text = cq_load::StringCode;

    ::cq_load::interned_relation_loaders! {
        relation Encoded(id: i64, label: Text, other: Text, annotation: OwnedUserType);
    }

    #[test]
    fn generated_interning_canonicalizes_full_rows_and_custom_scalar_fields() {
        let mut dictionaries = cq_load::Dictionaries::default();
        let rows = <relation_loader!(Encoded)>::intern(
            vec![
                (2, "z".into(), "a".into(), OwnedUserType("first".into())),
                (1, "a".into(), "z".into(), OwnedUserType("second".into())),
                (2, "z".into(), "a".into(), OwnedUserType("first".into())),
            ],
            &mut dictionaries,
        );
        assert_eq!(
            rows,
            [
                (
                    1,
                    StringCode(0),
                    StringCode(1),
                    OwnedUserType("second".into())
                ),
                (
                    2,
                    StringCode(1),
                    StringCode(0),
                    OwnedUserType("first".into())
                ),
            ]
        );
        assert_eq!(
            ::cq_storage::domain::exact(dictionaries.domain("label"), "missing"),
            Text::MAX
        );
        assert_eq!(
            dictionaries.select("label", |value| value == "a"),
            [(cq_load::StringCode(0),)]
        );
        assert!(dictionaries.get("id").is_none());
        assert!(dictionaries.get("annotation").is_none());
    }

    #[test]
    fn generated_interning_registers_empty_string_columns() {
        let mut dictionaries = cq_load::Dictionaries::default();
        assert!(<relation_loader!(Encoded)>::intern(Vec::new(), &mut dictionaries).is_empty());
        assert!(dictionaries.get("label").is_some());
        assert!(dictionaries.get("other").is_some());
        assert_eq!(
            ::cq_storage::domain::exact(dictionaries.domain("label"), ""),
            Text::MAX
        );
    }
}

#[test]
fn schema_column_names_survive_parse_errors_and_header_reordering() {
    let file = File::new("amount,label,id\n10,a,1\nwrong,b,2\n");
    let error = loaders::ReadingLoader::csv(
        file.path(),
        CsvOptions {
            headers: true,
            batch_size: 1,
            ..CsvOptions::default()
        },
    )
    .unwrap_err();
    assert_eq!(error.file, file.path());
    assert_eq!(error.line, 3);
    assert_eq!(error.column, "amount");
    assert_eq!(error.value, "wrong");
}

mod refined {
    use super::{CsvOptions, File};
    use cq_load::{Date, Decimal, Violation};

    cq_load::relation_loaders! {
        relation Line(order: i64 where 1..=6_000_000, line: i64 where 1..=7,
            price: Decimal where -100..1_000, ship: Date where 8036..=10561)
            where key(order, line), degree(order) <= 2, rows <= 4;
    }

    fn load(text: &str) -> cq_load::Result<Vec<(i64, i64, Decimal, Date)>> {
        let file = File::new(text);
        <relation_loader!(Line)>::csv_refined::<relation_refinement!(Line)>(file.path(), CsvOptions::default())
            .map(cq_load::Refined::into_inner)
    }

    /// The declaration's own refinement is what the refined entry point
    /// establishes: every range, key, degree and row bound, with negative and
    /// half-open endpoints in the stored integer unit.
    #[test]
    fn generated_refinements_are_established_by_refined_entry_points() {
        let rows = load("2,1,-1.00,1992-01-02\n1,2,9.99,1998-12-01\n1,1,0.00,1995-01-01\n2,1,-1.00,1992-01-02\n").unwrap();
        assert_eq!(rows.iter().map(|row| (row.0, row.1)).collect::<Vec<_>>(), [(1, 1), (1, 2), (2, 1)]);
        for (text, violation) in [
            ("0,1,0.00,1995-01-01\n", Violation::Range { row: 0, column: 0, value: 0, lo: 1, hi: 6_000_000 }),
            ("1,1,10.00,1995-01-01\n", Violation::Range { row: 0, column: 2, value: 1000, lo: -100, hi: 999 }),
            ("1,1,-1.01,1995-01-01\n", Violation::Range { row: 0, column: 2, value: -101, lo: -100, hi: 999 }),
            ("1,1,0.00,1992-01-01\n", Violation::Range { row: 0, column: 3, value: 8035, lo: 8036, hi: 10561 }),
            ("1,1,0.00,1995-01-01\n1,1,0.01,1995-01-01\n", Violation::Key { row: 0, columns: vec![0, 1] }),
            ("1,1,0.00,1995-01-01\n1,2,0.00,1995-01-01\n1,3,0.00,1995-01-01\n",
                Violation::Degree { row: 0, columns: vec![0], bound: 2 }),
            ("1,1,0.00,1995-01-01\n2,1,0.00,1995-01-01\n3,1,0.00,1995-01-01\n4,1,0.00,1995-01-01\n5,1,0.00,1995-01-01\n",
                Violation::Rows { rows: 5, bound: 4 }),
        ] {
            let error = load(text).unwrap_err();
            assert_eq!(error.refinement.as_deref(), Some(&violation), "{text}");
        }
    }
}

mod names {
    use super::{CsvOptions, File};

    #[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct R(String);
    impl cq_load::Load for R {
        fn load(value: &str) -> Result<Self, String> {
            Ok(Self(value.into()))
        }
    }

    ::cq_load::relation_loaders! {
        relation String(value: String);
        relation R(value: R);
        relation RLoader(id: i64);
        relation r#type(r#match: i32);
    }

    #[test]
    fn relation_names_preserve_owned_and_custom_type_names() {
        let text = File::new("hello\n");
        assert_eq!(
            <relation_loader!(String)>::csv(text.path(), CsvOptions::default()).unwrap(),
            [("hello".to_owned(),)]
        );
        assert_eq!(
            <relation_loader!(R)>::csv(text.path(), CsvOptions::default()).unwrap(),
            [(R("hello".into()),)]
        );
        let number = File::new("42\n");
        assert_eq!(
            <relation_loader!(RLoader)>::csv(number.path(), CsvOptions::default()).unwrap(),
            [(42_i64,)]
        );
        let raw = File::new("match\n7\n");
        assert_eq!(
            <relation_loader!(r#type)>::csv(
                raw.path(),
                CsvOptions {
                    headers: true,
                    ..CsvOptions::default()
                },
            )
            .unwrap(),
            [(7,)]
        );
    }
}

mod dispatch {
    use super::{CsvOptions, File};
    ::cq_load::relation_loaders! {
        relation Reading(id: i64, label: String, amount: i32);
    }

    #[test]
    #[allow(non_snake_case)]
    fn loaded_prefix_maps_execute_the_authored_query() {
        let file = File::new("1,a,10\n1,a,10\n1,b,20\n2,c,30\n");
        let expected = vec![
            (1, "a".to_owned(), 10),
            (1, "b".to_owned(), 20),
            (2, "c".to_owned(), 30),
        ];
        macro_rules! run {
            (struct $query:ident; relation $relation:ident($($columns:tt)*); $($rest:tt)*) => {{
                macro_rules! check {
                    ($method:ident, $prefix:literal) => {{
                        let $relation = <relation_loader!($relation)>::$method::<$prefix>(
                            file.path(), CsvOptions::default(),
                        ).unwrap();
                        let mut actual = ::mini_linq::compile! { pipeline { }
                            struct $query; relation $relation($($columns)*); $($rest)*
                        }
                            .map(|(id, label, amount)| (*id, label.clone(), *amount))
                            .collect::<Vec<_>>();
                        actual.sort();
                        assert_eq!(actual, expected);
                    }};
                }
                check!(csv_hash, 0);
                check!(csv_hash, 1);
                check!(csv_hash, 2);
                check!(csv_hash, 3);
                check!(csv_btree, 0);
                check!(csv_btree, 1);
                check!(csv_btree, 2);
                check!(csv_btree, 3);
            }};
        }
        crate::authored::with_query!(run);
    }
}

mod columnar {
    use super::{CsvOptions, File};
    use cq_storage::scan::{
        BlockRows, Bytes, Family, OrdinalDecode, Plain, ScanColumn, VECTOR_ROWS,
    };

    type Integer = i64;

    ::cq_load::columnar_relation_loaders! {
        relation Reading(id: Integer @ bytes, amount: i32 @ plain);
        relation r#type(r#match: i64 @ plain);
    }

    mod ordinary {
        ::cq_load::relation_loaders! {
            relation Reading(id: i64, amount: i32);
        }
    }

    pub(super) fn decode<T: OrdinalDecode, F: Family>(
        column: &ScanColumn<T, F>,
        initial: T,
    ) -> Vec<T> {
        let mut output = Vec::with_capacity(column.len());
        let mut values = [initial; VECTOR_ROWS];
        for (block, header) in column.headers().iter().enumerate() {
            for vector in 0..(header.rows as usize).div_ceil(VECTOR_ROWS) {
                let len = column.decode_vector(block, vector, &mut values);
                output.extend_from_slice(&values[..len]);
            }
        }
        output
    }

    #[test]
    fn explicit_mixed_families_match_plain_rows_across_batches_and_partial_blocks() {
        use std::fmt::Write;

        let mut contents = String::from("amount,id\n");
        for row in 0..(2 * VECTOR_ROWS + 17) {
            writeln!(contents, "{},{}", row % 7, row / 3).unwrap();
        }
        let file = File::new(&contents);
        let options = CsvOptions {
            headers: true,
            batch_size: 137,
            ..CsvOptions::default()
        };
        let block_rows = BlockRows::new(VECTOR_ROWS as u32).unwrap();
        let table =
            <relation_loader!(Reading)>::csv(file.path(), options, block_rows, true).unwrap();
        let expected = ordinary::ReadingLoader::csv(file.path(), options).unwrap();
        let (ids, amounts) = table.columns();
        cq_storage::scan::family::<Bytes, _>(ids);
        cq_storage::scan::family::<Plain, _>(amounts);
        assert_eq!(table.len(), expected.len());
        assert_eq!(table.block_rows(), block_rows);
        assert_eq!(ids.headers().len(), 3);
        assert_eq!(ids.headers()[2].rows, 17);
        assert_eq!(ids.summaries().unwrap().len(), 3);
        assert_eq!(amounts.summaries().unwrap().len(), 3);
        let mut actual = decode(ids, 0)
            .into_iter()
            .zip(decode(amounts, 0))
            .collect::<Vec<_>>();
        actual.sort_unstable();
        assert_eq!(actual, expected);
    }

    #[test]
    fn empty_and_raw_named_columns_keep_authored_layout_without_summaries() {
        let block_rows = BlockRows::new(VECTOR_ROWS as u32).unwrap();
        let empty = File::new("");
        let table =
            ReadingLoader::csv(empty.path(), CsvOptions::default(), block_rows, false).unwrap();
        assert_eq!(table.len(), 0);
        assert!(table.columns().0.headers().is_empty());
        assert!(table.columns().0.summaries().is_none());
        let file = File::new("match\n-7\n-7\n");
        let table = <relation_loader!(r#type)>::csv(
            file.path(),
            CsvOptions {
                headers: true,
                ..CsvOptions::default()
            },
            block_rows,
            false,
        )
        .unwrap();
        assert_eq!(decode(&table.columns().0, 0), [-7]);
        assert!(table.columns().0.summaries().is_none());
    }

    #[test]
    fn columnar_parse_errors_retain_source_coordinates_and_field_names() {
        let file = File::new("amount,id\n10,1\nwrong,2\n");
        let error = ReadingLoader::csv(
            file.path(),
            CsvOptions {
                headers: true,
                batch_size: 1,
                ..CsvOptions::default()
            },
            BlockRows::new(VECTOR_ROWS as u32).unwrap(),
            true,
        )
        .err()
        .unwrap();
        assert_eq!(error.file, file.path());
        assert_eq!(error.line, 3);
        assert_eq!(error.column, "amount");
        assert_eq!(error.value, "wrong");
    }
}

mod columnar_interned {
    use super::{CsvOptions, File, columnar::decode};
    use cq_storage::scan::{BlockRows, Bytes, Plain, VECTOR_ROWS};

    type Code = cq_load::StringCode;

    ::cq_load::interned_relation_loaders! {
        columnar;
        relation Encoded(id: i64 @ plain, label: Code @ bytes, other: Code @ plain);
    }

    mod ordinary {
        ::cq_load::interned_relation_loaders! {
            relation Encoded(id: i64, label: cq_load::StringCode, other: cq_load::StringCode);
        }
    }

    #[test]
    fn final_dictionary_codes_are_encoded_in_each_authored_family() {
        use std::fmt::Write;

        let mut contents = String::from("other,label,id\n");
        let mut source = Vec::new();
        for row in 0..(2 * VECTOR_ROWS + 9) {
            let label = if row < VECTOR_ROWS + 1 { "z" } else { "a" };
            let other = if row % 2 == 0 { "a" } else { "z" };
            let id = (row / 3) as i64;
            writeln!(contents, "{other},{label},{id}").unwrap();
            source.push((id, label.to_owned(), other.to_owned()));
        }
        let mut expected_dictionaries = cq_load::Dictionaries::default();
        let expected = ordinary::EncodedLoader::intern(source, &mut expected_dictionaries);
        let file = File::new(&contents);
        let mut dictionaries = cq_load::Dictionaries::default();
        let table = <relation_loader!(Encoded)>::csv_interned(
            file.path(),
            CsvOptions {
                headers: true,
                batch_size: 137,
                ..CsvOptions::default()
            },
            BlockRows::new(VECTOR_ROWS as u32).unwrap(),
            true,
            &mut dictionaries,
        )
        .unwrap();
        let (ids, labels, others) = table.columns();
        cq_storage::scan::family::<Bytes, _>(labels);
        cq_storage::scan::family::<Plain, _>(others);
        let actual = decode(ids, 0)
            .into_iter()
            .zip(decode(labels, Code::MAX))
            .zip(decode(others, Code::MAX))
            .map(|((id, label), other)| (id, label, other))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
        let blocks = expected.len().div_ceil(VECTOR_ROWS);
        assert_eq!(labels.headers().len(), blocks);
        assert_eq!(
            labels.headers().last().unwrap().rows as usize,
            expected.len() - (blocks - 1) * VECTOR_ROWS,
        );
        assert_eq!(labels.summaries().unwrap().len(), blocks);
        for column in ["label", "other"] {
            for value in ["a", "z", "absent"] {
                assert_eq!(
                    cq_storage::domain::exact(dictionaries.domain(column), value),
                    cq_storage::domain::exact(expected_dictionaries.domain(column), value),
                );
            }
        }
        assert!(dictionaries.get("id").is_none());
    }

    #[test]
    fn empty_columnar_interned_input_publishes_empty_dictionaries() {
        let file = File::new("");
        let mut dictionaries = cq_load::Dictionaries::default();
        let table = EncodedLoader::csv_interned(
            file.path(),
            CsvOptions::default(),
            BlockRows::new(VECTOR_ROWS as u32).unwrap(),
            false,
            &mut dictionaries,
        )
        .unwrap();
        assert_eq!(table.len(), 0);
        assert!(table.columns().1.headers().is_empty());
        assert!(table.columns().1.summaries().is_none());
        assert!(dictionaries.get("label").is_some());
        assert!(dictionaries.get("other").is_some());
        assert_eq!(
            cq_storage::domain::exact(dictionaries.domain("label"), ""),
            Code::MAX
        );
    }
}
