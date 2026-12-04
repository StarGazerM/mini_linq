//! Test tooling for `certify ra-validate-surface`: for each `*.tokens` file
//! holding a surface CQ program's token text (a `cq` payload or an exported
//! `*.cq.tokens`), writes `<stem>.surface.sexp` next to it with
//! `cq_testkit::certify::surface_document`, or prints `<file>\tunsupported\t<reason>`.
use cq_testkit::cq;

fn main() {
    for path in std::env::args().skip(1) {
        let text = std::fs::read_to_string(&path).expect("read tokens");
        let stem = path.strip_suffix(".tokens").unwrap_or(&path);
        let out = format!("{stem}.surface.sexp");
        match syn::parse_str::<cq::Program>(&text)
            .map_err(|e| format!("parse: {e}"))
            .and_then(|p| cq_testkit::certify::surface_document(&p))
        {
            Ok(doc) => std::fs::write(&out, doc).expect("write surface"),
            Err(reason) => println!("{path}\tunsupported\t{reason}"),
        }
    }
}
