//! Per-run result certificates for device-run Sequence fixtures
//! (certify/gpu-cert/README.md).
//!
//! Each test runs fixtures of group.rs, i64.rs and rows.rs on the device
//! through `certified_sequence!` (the `sequence!` expression plus its graded
//! stack text) and writes one certificate per run under
//! `$CARGO_TARGET_TMPDIR/gpu-certificates/<run>/`: the grade text, the
//! stored relations, the parameters and the published answers. The tests
//! still assert the fixtures' expected answers; `gpucert check` (certify/
//! gpu-cert) checks the certificates against the verified Sequence meaning.
use cq_gpu_runtime::{Codec, DeviceColumns, Dictionary, Pool};
use cq_gpu_sequence_runtime::Result;

/// Certificate values and rows (gpucert.ml FORMAT).
trait Value {
    fn text(&self) -> String;
}
macro_rules! integers {
    ($($t:ty),*) => { $(impl Value for $t { fn text(&self) -> String { self.to_string() } })* };
}
integers!(i32, i64, u32, usize);
impl<T: Value> Value for Option<T> {
    fn text(&self) -> String {
        match self {
            None => "N".into(),
            Some(value) => format!("S{}", value.text()),
        }
    }
}
trait Row {
    fn text(&self) -> String;
}
macro_rules! tuples {
    ($(($($name:ident $index:tt),+))*) => { $(
        impl<$($name: Value),+> Row for ($($name,)+) {
            fn text(&self) -> String { [$(self.$index.text()),+].join(" ") }
        }
    )* };
}
tuples! { (A 0) (A 0, B 1) (A 0, B 1, C 2) (A 0, B 1, C 2, D 3, E 4) }

fn write_certificate(run: &str, grade: &str, relations: &[(&str, Vec<String>)], answers: &[String]) {
    let directory = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("gpu-certificates").join(run);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("certificate.txt"), "stage s0\n").unwrap();
    std::fs::write(directory.join("s0.grade"), grade).unwrap();
    std::fs::write(directory.join("s0.params"), "").unwrap();
    let mut db = String::new();
    for (name, rows) in relations {
        db.push_str(&format!("relation {name} {}\n", rows.len()));
        for row in rows {
            db.push_str(row);
            db.push('\n');
        }
    }
    std::fs::write(directory.join("s0.db"), db).unwrap();
    let mut text = format!("answers {}\n", answers.len());
    for row in answers {
        text.push_str(row);
        text.push('\n');
    }
    std::fs::write(directory.join("s0.answers"), text).unwrap();
}

fn rows<R: Row>(rows: &[R]) -> Vec<String> {
    rows.iter().map(Row::text).collect()
}

#[test]
fn certified_grouped_counts_sums_extrema() -> Result<()> {
    let pool = Pool::new(0, 0, 0)?;
    for (run, raw) in [
        // A repeated stored tuple: the run is outside the set premise (db_sets).
        ("group_counts_repeated", vec![(1u32, 1u32, 5i64), (1, 1, 5), (1, 2, 5), (2, 1, -7)]),
        ("group_counts", vec![(1u32, 1u32, 5i64), (1, 2, 5), (2, 1, -7)]),
        ("group_counts_empty", vec![]),
    ] {
        let data = DeviceColumns::from_rows(pool.clone(), &raw, &mut Dictionary::default(), &[Codec::For; 3])?;
        let (result, grade) = cq_gpu_sequence_test_macros::certified_sequence! {
            physical {
                relation R(k:u32,id:u32,value:i64) = (&data);
                r = let canon rename R {k -> k,id -> id,value -> value};
                grouped = let group r by [k] { n:usize=count(); total:i64=sum(value); low:Option<i64> = min(value); high:Option<i64> = max(value); };
                return grouped as answer(k,n,total,low,high);
            }
            structures { providers { device_columns = ::cq_gpu_runtime::DeviceColumns<_> { reads [], build typed, abi columns, bounds resident_columns }; radix_set = ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()> { reads [distinct, resident], build inferred }; grouped_rows = ::cq_gpu_sequence_runtime::group::GroupedRows<_> { reads [exact, range, membership], build typed }; group_map = ::std::collections::HashMap<_, _, ::cq_storage::HashState> { reads [], build typed }; }
                r host scan = @device_columns input { keys 0; columns [u32 => u32, u32 => u32, i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(u32,u32,i64)> [];
                r rows = @radix_set as ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()>;
                r canon = rows;
                grouped rows = @grouped_rows as ::cq_gpu_sequence_runtime::group::GroupedRows<_>;
                grouped group = @group_map as ::std::collections::HashMap<_, (usize, i64, Option<i64>, Option<i64>)>;
            }
            sequence {
                source=store rows r;
                feed=canon flatten tile 256 source;
                valuations=store feed;
                result=store group grouped valuations;
                output count;
            }
            graded gpu {source at host; feed at device.block; valuations at host; result at host;}
        };
        let actual: Vec<(u32, usize, i64, Option<i64>, Option<i64>)> = result.to_host()?;
        if raw.is_empty() {
            assert!(actual.is_empty());
        } else {
            assert_eq!(actual, vec![(1, 2, 10, Some(5), Some(5)), (2, 1, -7, Some(-7), Some(-7))]);
        }
        write_certificate(run, &grade, &[("R", rows(&raw))], &rows(&actual));
    }
    Ok(())
}

#[test]
fn certified_keyed_group_filters_before_folding() -> Result<()> {
    let pool = Pool::new(0, 0, 0)?;
    for (run, raw) in [
        ("keyed_group_0", vec![(1u32, 1u32, 5i64), (1, 2, 5), (2, 1, -7)]),
        ("keyed_group_1", vec![(2, 1, -7)]),
        ("keyed_group_2", vec![]),
    ] {
        let data = DeviceColumns::from_rows(pool.clone(), &raw, &mut Dictionary::default(), &[Codec::For; 3])?;
        let (result, grade) = cq_gpu_sequence_test_macros::certified_sequence! {
            physical {
                relation R(k:u32,id:u32,value:i64) = (&data);
                r = pipe rename R {k -> k,id -> id,value -> value};
                f = let canon select r if (value > 0);
                grouped = let group f by [k] {
                    n:usize=count(); total:i64=sum(value);
                    low:Option<i64> = min(value); high:Option<i64> = max(value);
                };
                return grouped as answer(k,n,total,low,high);
            }
            structures { providers { device_columns = ::cq_gpu_runtime::DeviceColumns<_> { reads [], build typed, abi columns, bounds resident_columns }; radix_set = ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()> { reads [distinct, resident], build inferred }; grouped_rows = ::cq_gpu_sequence_runtime::group::GroupedRows<_> { reads [exact, range, membership], build typed }; group_map = ::std::collections::HashMap<_, _, ::cq_storage::HashState> { reads [], build typed }; }
                r host scan = @device_columns input { keys 0; columns [u32 => u32, u32 => u32, i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(u32,u32,i64)> [];
                f rows = @radix_set as ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()>;
                f canon = rows;
                grouped rows = @grouped_rows as ::cq_gpu_sequence_runtime::group::GroupedRows<_>;
                grouped group = @group_map as ::std::collections::HashMap<_, (usize, i64, Option<i64>, Option<i64>)>;
            }
            sequence {
                source=rows r;
                feed=compact f source;
                result=store group grouped feed;
                output count;
            }
            graded gpu {source at host; feed at host; result at host;}
        };
        let actual: Vec<(u32, usize, i64, Option<i64>, Option<i64>)> = result.to_host()?;
        assert_eq!(
            actual,
            if raw.iter().all(|row| row.2 <= 0) { vec![] } else { vec![(1, 2, 10, Some(5), Some(5))] }
        );
        write_certificate(run, &grade, &[("R", rows(&raw))], &rows(&actual));
    }
    Ok(())
}

#[test]
fn certified_whole_input_fold() -> Result<()> {
    let pool = Pool::new(0, 0, 0)?;
    for count in [0usize, 5, 100_003] {
        let raw: Vec<_> = (0..count).map(|n| (n as i64 - 7,)).collect();
        let data = DeviceColumns::from_rows(pool.clone(), &raw, &mut Dictionary::default(), &[Codec::For])?;
        let (result, grade) = cq_gpu_sequence_test_macros::certified_sequence! {
            physical {
                relation R(a:i64) = (&data);
                r = let canon rename R {a -> a};
                total = pipe group r by [] { sum:i64 = sum(a); };
                return total as answer(sum);
            }
            structures { providers { device_columns = ::cq_gpu_runtime::DeviceColumns<_> { reads [], build typed, abi columns, bounds resident_columns }; radix_set = ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()> { reads [distinct, resident], build inferred }; }
                r host scan = @device_columns input { keys 0; columns [i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(i64,)> [];
                r rows = @radix_set as ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()>;
                r canon = rows;
            }
            sequence {
                input = rows r;
                result = store group total input;
                output count;
            }
            graded gpu { input at host; result at host; }
        };
        let actual: Vec<(i64,)> = result.to_host()?;
        assert_eq!(actual, vec![(raw.iter().map(|row| row.0).sum::<i64>(),)]);
        write_certificate(&format!("whole_fold_{count}"), &grade, &[("R", rows(&raw))], &rows(&actual));
    }
    Ok(())
}

#[test]
fn certified_two_key_membership_capacity_growth() -> Result<()> {
    let pool = Pool::new(0, 0, 0)?;
    let span = 1i64 << 16;
    let raw = vec![(0i64, 7i64), (0, span + 7), (0, -span + 7), (0, 8), (1, 7)];
    let edges = DeviceColumns::from_rows(pool.clone(), &raw, &mut Dictionary::default(), &[Codec::For, Codec::For])?;
    for (position, count) in [1, 1, 2, raw.len(), 1].into_iter().enumerate() {
        let stored = DeviceColumns::from_rows(pool.clone(), &raw[..count], &mut Dictionary::default(), &[Codec::For, Codec::For])?;
        let (output, grade) = cq_gpu_sequence_test_macros::certified_sequence! {
        physical {
            relation R(a:i64,c:i64) = (&edges);
            relation S(a:i64,c:i64) = (&stored);
            l = pipe rename R {a -> a,c -> c};
            s = let rename S {a -> a,c -> c};
            checked = let canon semi eager [a,c] l,s;
            return checked as answer(a,c);
        }
        structures { providers { device_columns = ::cq_gpu_runtime::DeviceColumns<_> { reads [], build typed, abi columns, bounds resident_columns }; range_provider = ::cq_gpu_sequence_runtime::RangeProvider { reads [exact, range, membership], build inferred, abi range, contiguous_range }; radix_set = ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()> { reads [distinct, resident], build inferred }; }
            l host scan = @device_columns input { keys 0; columns [i64 => i64, i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(i64,i64)> [];
            s host scan = @device_columns input { keys 0; columns [i64 => i64, i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(i64,i64)> [];
            s = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider [a][c];
            s rows = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider;
            checked rows = @radix_set as ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()>;
            checked canon = rows;
        }
        sequence {
            Edges = store rows l;
            ByA = store rows s;
            result = store capacity 0 canon compact checked lookup s [a,c]
                flatten tile 1024 items 4 Edges;
            output count;
        }
        graded gpu { Edges at host; ByA at host; result at device; }
        };
        let mut actual: Vec<(i64, i64)> = output.to_host()?;
        actual.sort_unstable();
        let mut expected = raw[..count].to_vec();
        expected.sort_unstable();
        assert_eq!(actual, expected);
        write_certificate(
            &format!("two_key_membership_{position}"),
            &grade,
            &[("R", rows(&raw)), ("S", rows(&raw[..count]))],
            &rows(&actual),
        );
    }
    Ok(())
}

#[test]
fn certified_row_paths_through_membership_steps() -> Result<()> {
    let pool = Pool::new(0, 0, 0)?;
    let raw = vec![(0i64, 7i64), (0, 8), (1, 7), (2, 9)];
    let edges = DeviceColumns::from_rows(pool.clone(), &raw, &mut Dictionary::default(), &[Codec::For, Codec::For])?;
    let stored = DeviceColumns::from_rows(pool.clone(), &raw[..1], &mut Dictionary::default(), &[Codec::For, Codec::For])?;
    macro_rules! run {
        ($run:literal [$($checked:tt)*] $($term:tt)*) => {{
            let (output, grade) = cq_gpu_sequence_test_macros::certified_sequence! {
            physical {
                relation R(a:i64,c:i64) = (&edges);
                relation S(a:i64,c:i64) = (&stored);
                $($checked)*
                return checked as answer(a,c);
            }
            structures { providers { device_columns = ::cq_gpu_runtime::DeviceColumns<_> { reads [], build typed, abi columns, bounds resident_columns }; range_provider = ::cq_gpu_sequence_runtime::RangeProvider { reads [exact, range, membership], build inferred, abi range, contiguous_range }; radix_set = ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()> { reads [distinct, resident], build inferred }; }
                l host scan = @device_columns input { keys 0; columns [i64 => i64, i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(i64,i64)> [];
                s host scan = @device_columns input { keys 0; columns [i64 => i64, i64 => i64] } as ::cq_gpu_runtime::DeviceColumns<'static,(i64,i64)> [];
                s = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider [a][c];
                s rows = @range_provider as ::cq_gpu_sequence_runtime::RangeProvider;
                checked rows = @radix_set as ::gpu_datalog_runtime::RadixLayout<::gpu_datalog_runtime::radix_run::EncodedRow, (), ::gpu_datalog_runtime::radix_run::PackedRow, u64, ()>;
                checked canon = rows;
            }
            sequence {
                Edges = store rows l;
                ByA = store rows s;
                result = store capacity 0 canon $($term)* flatten tile 1024 items 4 Edges;
                output count;
            }
            graded gpu { Edges at host; ByA at host; result at device; }
            };
            let mut actual: Vec<(i64, i64)> = output.to_host()?;
            actual.sort_unstable();
            write_certificate($run, &grade, &[("R", rows(&raw)), ("S", rows(&raw[..1]))], &rows(&actual));
            actual
        }};
    }
    let semi = [(0i64, 7i64)];
    let anti = [(0i64, 8i64), (1, 7), (2, 9)];
    let lowered = run!("membership_lowered" [l = pipe rename R {a -> a,c -> c}; s = let rename S {a -> a,c -> c};
        checked = let canon semi eager [a,c] l,s;] compact checked lookup s [a,c]);
    assert_eq!(lowered, semi);
    let mapped = run!("membership_semi_map" [l = pipe rename R {a -> a,c -> c}; s = let rename S {a -> a,c -> c};
        checked = let canon semi eager [a,c] l,s;] map checked);
    assert_eq!(mapped, semi);
    let mapped = run!("membership_anti_map" [l = pipe rename R {a -> a,c -> c}; s = let rename S {a -> a,c -> c};
        checked = let canon anti eager [a,c] l,s;] map checked);
    assert_eq!(mapped, anti);
    let kept = run!("membership_semi_select" [l = pipe rename R {a -> a,c -> c}; s = let rename S {a -> a,c -> c};
        kept = pipe semi eager [a,c] l,s; checked = let canon select kept if (a = 0i64);] compact checked);
    assert_eq!(kept, semi);
    let dropped = run!("membership_anti_select" [l = pipe rename R {a -> a,c -> c}; s = let rename S {a -> a,c -> c};
        kept = pipe anti eager [a,c] l,s; checked = let canon select kept if (a = 0i64);] compact checked);
    assert_eq!(dropped, [(0i64, 8i64)]);
    Ok(())
}
