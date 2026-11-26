//! Every IDB relation of the mini engine equals the reference digests
//! (`design-notes/polonius/reference/<dataset>.digests.tsv`, copied here).
//! Datasets are the per-body integer facts; `POLONIUS_DATASETS` overrides
//! their default location.
use polonius_shared::{Facts, check_digests, read_digests};
use std::path::{Path, PathBuf};

fn datasets() -> PathBuf {
    std::env::var_os("POLONIUS_DATASETS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/home/stargazermiao/ljx/OOC/polonius/datasets"))
}

fn exact(dataset: &str, run: fn(Facts) -> polonius_shared::Results) {
    let facts = Facts::load(&datasets().join(dataset)).expect("dataset (set POLONIUS_DATASETS)");
    let mut results = run(facts);
    assert_eq!(results.normalize(), vec![], "outputs are sets");
    let reference = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/reference/{dataset}.digests.tsv"));
    let compared = check_digests(&results.digests(), &read_digests(&reference).unwrap()).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(compared, 22);
}

#[test]
fn syn_parse_rest_of_item() {
    exact("syn-parse_rest_of_item", polonius_mini::run);
}

#[test]
fn regex_automata_dense_fmt() {
    exact("regex-automata-dense-fmt", polonius_mini::run);
}

#[test]
fn syn_parse_rest_of_item_delta_first() {
    exact("syn-parse_rest_of_item", polonius_mini::run_delta_first);
}

#[test]
fn regex_automata_dense_fmt_delta_first() {
    exact("regex-automata-dense-fmt", polonius_mini::run_delta_first);
}
