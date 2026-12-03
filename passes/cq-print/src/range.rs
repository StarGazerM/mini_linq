//! A closed exact unary Bounded read uses the recorded native range or
//! ordered read, or a scan, never a build.
use crate::{Context, expressions::term_reference};
use cq_lang_structures::physical;
use cq_lang_structures::syntax::{self, bounded::ReadTest, constraint::Comparison, symbol_name};
use proc_macro2::TokenStream;
use quote::quote;

impl Context<'_> {
    /// Formal rule IF-Range: a recorded native `range` read seeks, a native
    /// `ordered` read cuts a window from the recorded exact closed bounds of
    /// the Physical read. The window enforces every discharged source (D3);
    /// only recorded residual tests run on its rows. Other reads scan and
    /// test the read's complete stream condition with no build.
    pub fn host_range(&self, name: &str, bounded: &physical::Bounded) -> Option<TokenStream> {
        let read = &bounded.read;
        let input = symbol_name(&read.right);
        if !self.analysis.host_read(&input) {
            return None;
        }
        debug_assert!(bounded.closed_window(), "checked executable range read");
        let rows = self.profile_stream(&input, self.host_scan(&input));
        let rows = self.profile_input(name, rows);
        let column = symbol_name(&read.search.column);
        let access = self.host_access(
            &input,
            Some(cq_lang_structures::ReaderRef::Result(name.into())),
            std::slice::from_ref(&column),
        );
        let Some(native) = &access.native else {
            // No window enforces the bounds: test the complete stream condition.
            return Some(read.stream_predicates().fold(rows, |rows, (_, test)| {
                let ReadTest::Select(theta) = test.as_ref() else {
                    unreachable!("an executable range read carries no guard")
                };
                self.filter_rows(&input, theta, rows)
            }));
        };
        let ty = &self.infos[&input].types[&column];
        let host = &access.value;
        let bound = |lower: bool| {
            let mut result = quote!(::core::ops::Bound::Unbounded);
            for b in &read.search.bounds {
                let (is_lower, inclusive) = match b.op {
                    Comparison::Gt(_) => (true, false),
                    Comparison::Ge(_) => (true, true),
                    Comparison::Lt(_) => (false, false),
                    Comparison::Le(_) => (false, true),
                    Comparison::Eq(_) | Comparison::Ne(_) => unreachable!("checked ordered bound"),
                };
                if is_lower != lower {
                    continue;
                }
                let v = term_reference(&b.term, &self.parameters);
                let entry = if inclusive {
                    quote!(::core::ops::Bound::Included((#v,)))
                } else {
                    quote!(::core::ops::Bound::Excluded((#v,)))
                };
                result = if lower {
                    quote!(::cq_storage::intersect_lower(#result, #entry))
                } else {
                    quote!(::cq_storage::intersect_upper(#result, #entry))
                };
            }
            result
        };
        let low = bound(true);
        let high = bound(false);
        let fields = access.key.iter().chain(&access.payload).map(|c| {
            if self.carried(&input).contains(c) {
                self.access(&input, c)
            } else {
                quote!(_)
            }
        });
        let row = self.carrier(&input, |c| self.access(&input, c));
        let window = if native.read == syntax::HostRead::Range {
            quote!(::cq_storage::dispatch::range::<_, (&#ty,)>(#host, #low, #high))
        } else {
            quote!(::cq_storage::dispatch::window::<_, (&#ty,)>(&#host, #low, #high))
        };
        let rows = quote!(::core::iter::Iterator::map(#window, move |(#(#fields,)*)| #row));
        let rows = self.profile_stream(&input, rows);
        let mut rows = self.profile_input(name, rows);
        for p in bounded.residuals() {
            let ReadTest::Select(theta) = &p.test else {
                unreachable!("an executable range read carries no guard")
            };
            rows = self.filter_rows(&input, theta, rows);
        }
        Some(rows)
    }

    fn filter_rows(&self, input: &str, theta: &syntax::algebra::Theta, rows: TokenStream) -> TokenStream {
        let condition = self.relational_condition(theta);
        let columns = crate::columns_used(theta).into_iter().collect::<Vec<_>>();
        let pattern = self.bind_columns(input, &columns, true);
        quote!(::core::iter::Iterator::filter(#rows, move |#[allow(unused_variables)] #pattern| ::cq_storage::residual(#condition)))
    }
}
