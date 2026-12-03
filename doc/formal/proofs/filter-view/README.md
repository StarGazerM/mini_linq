# Filter rules as views (DL-Specialize, DL-FilterView, DL-SubtreeView)

Semantics: an atom `R(c̄, x̄)` with constants, or an atom-local repeat `R(x, x, ȳ)`, reads a derived relation `R_P(x̄)` defined by the explicit filter rule `R_P(x̄) :- R(c̄, x̄)`.

Lowering of a filter rule: a view of R, maintained from R's admitted delta in the same publication (DL-FilterView). Reusing an existing index is the realization DL-SubtreeView, which requires P's columns to lead that index's order.

## Results (`FilterView.v`, all `Closed under the global context`)

| result | statement | used by |
|---|---|---|
| `sel_minus` | σ(D∖R) = σD ∖ σR | delta admission commutes with σ |
| `view_invariant` | the view maintained from admitted fresh rows equals σ_P R in every round | DL-FilterView: no lag |
| `view_delta` | the view's delta σ(fresh) equals σD ∖ view, its own same-round admission | DL-FilterView delta |
| `specialize_const`, `proj_injective_const` | R_P reads exactly the atom's rows; dropping the fixed columns is injective on σ_P R | DL-Specialize, constants |
| `specialize_repeat`, `proj_injective_repeat` | the same for an atom-local repeat | DL-Specialize, repeats |
| `prefix_convex`, `subtree_contiguous` | in a lexicographically strongly sorted run, any row between two rows with prefix p has prefix p | DL-SubtreeView: [lo, hi) |
| `subtree_suffix_order` | inside the subtree, order = order of the remaining columns | keyed reads of R_P use the rest of the order |
| `nonleading_not_contiguous` | counterexample: a filter on a non-leading column is not contiguous | the precondition is necessary |

Modelling notes:
- Relations are predicates (set semantics), as admitted Datalog relations are.
- Rows in §3 are `list nat` keys in the layout's column order; codec-encoded words compare in the same order as their codes.
- §2 models a row as (fixed part, rest) after the column permutation, so the column bijection is not restated.

## Independent model (`filter_model.py`)

The model draws random rounds, relations and sorted runs, and checks the four properties. Every mutation must be caught at least once:
- lagged rule variant;
- delta from candidates;
- projection drops a free column;
- repeat drops a free column;
- prefix on a non-leading column;
- subtree bound off by one.

## Reproduce

```
make -C doc/formal proofs
python3 doc/formal/proofs/filter-view/filter_model.py   # 4 checks 4000/4000; 6 mutations caught; exit 0
```
