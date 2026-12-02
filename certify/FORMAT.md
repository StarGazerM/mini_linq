# certify input format

One file holds one case: declarations, host parameters, an input instance and
one program. `certify eval-cq FILE` reads a `(cq ...)` case, `certify eval-ra
FILE` an `(ra ...)` case. Whitespace is free; `;` starts a comment that runs to
the end of the line.

The reader (`bin/sexp.ml`, `bin/decode.ml`) is hand-written OCaml. It is **not
verified** and is part of the trusted base until Phase 2 replaces it (see
`README.md`).

## Case

```
(cq | ra
  (decls (R c0 c1 ...) ...)        ; input relations and their column names, in declared order
  (params (name VALUE) ...)        ; host names the enclosing Rust supplies (closed parameters)
  (db (R (VALUE ...) ...) ...)     ; one finite list of positional tuples per declared relation
  (program PROGRAM))
```

`VALUE` is a decimal integer (optionally negative, arbitrary size) or `true` /
`false`. Every declared relation must appear in `db` and every tuple must have
the declared width; otherwise `certify` reports no answer.

## CQ normal form (`theories/CQ.v`)

```
PROGRAM ::= (query (head x ...) (body ITEM ...) (captures CAPTURE ...))
ITEM    ::= (atom R ARG ...)               ; positive atom, ARG ::= (var x) | (lit VALUE)
          | (not R NARG ...)               ; negated atom, NARG ::= TERM | _
          | (identity x (var y))           ; normalisation identity x = y
          | (identity x (lit VALUE))       ; normalisation identity x = literal
          | (where PRED)                   ; explicit relational predicate
          | (if EXPR)                      ; opaque Rust guard (also `if capture c`: EXPR = (var c))
          | (let x EXPR)                   ; opaque scalar Rust binding, one identifier
          | (for x GEN)                    ; opaque finite generator, one identifier
          | (union (ITEM ...) (ITEM ...) ...)     ; { B1 } | { B2 } | ...
          | (fallback (ITEM ...) (ITEM ...) ...)  ; { B1 } else { B2 } else ...
CAPTURE ::= (let x EXPR) | (if EXPR)       ; host-once captures, in dependency order
TERM    ::= (var x) | (lit VALUE) | (closed EXPR)
PRED    ::= (cmp OP TERM TERM)             ; OP ::= = | != | < | <= | > | >=
          | (between TERM TERM TERM)       ; inclusive range
          | (in TERM VALUE ...)            ; literal membership
          | (or (PRED ...) (PRED ...) ...) ; disjunction of conjunctions
```

Head names are row variables or capture/parameter names.

## RA′ (`theories/RA.v`)

```
PROGRAM ::= (plan (captures CAPTURE ...) (defs (NAME OP) ...) (output NAME (x ...)))
OP      ::= (unit)
          | (rename R ((source target) ...) ((column TERM) ...))  ; mapping, then constants
          | (join l r) | (semijoin l r)
          | (project r (x ...))
          | (select r ((x (var y)|(lit VALUE)) ...) (PRED ...))  ; Theta: equalities, constraints
          | (guard r EXPR SCOPE)
          | (bind r x EXPR SCOPE) | (bind-for r x GEN SCOPE)
          | (union (r ...) ORIGIN)
          | (anti (x ...) l r)
SCOPE   ::= none | (x ...)                 ; recorded `scope[..]`, not meaning
ORIGIN  ::= none | (block (free x ...) (interface x ...) (fallback true|false)
                          (over NAME|none) (domain NAME|none))   ; recorded, not meaning
```

## Rust fragment (`theories/RustFragment.v`)

```
EXPR ::= (var x) | (int N) | (bool true|false)
       | (neg EXPR) | (not EXPR)
       | (+ EXPR EXPR) | (- EXPR EXPR) | (* EXPR EXPR) | (/ EXPR EXPR) | (% EXPR EXPR)
       | (== EXPR EXPR) | (!= EXPR EXPR) | (< EXPR EXPR) | (<= EXPR EXPR)
       | (> EXPR EXPR) | (>= EXPR EXPR)
       | (&& EXPR EXPR) | (|| EXPR EXPR)
       | (let x EXPR EXPR)                 ; { let x = e; body }
GEN  ::= (range EXPR EXPR) | (range= EXPR EXPR)   ; lo..hi, lo..=hi
       | (vec EXPR ...)                    ; vec![..], [..], std::iter::empty()
       | (let x EXPR GEN)                  ; { let x = e; g }
       | (map x GEN EXPR) | (map _ GEN EXPR)      ; g.map(|x| e)
```

### How the encoder maps Rust syntax to the fragment

`testkit/cq-testkit/src/certify.rs` (`cq_testkit::certify`, shared by both
exporters and `cargo xtask certify`) translates `syn::Expr` syntactically.
These identity readings are the encoder's, not the verified code's:

* `x.to_owned()`, `x.clone()`, `Clone::clone(x)` (also fully qualified as
  `::core::clone::Clone::clone(x)`, as the recursion surface emits it),
  `Some(x).unwrap()`, `std::convert::identity(x)`, `*x` and parentheses
  denote `x`;
* `i32::MAX`, `i32::MIN`, `i64::MAX`, `i64::MIN`, `u32::MAX`, `u64::MAX`,
  `usize::MAX` and the unsigned `MIN`s become integer literals;
* integer literal suffixes are dropped (`5i64` is `5`);
* `let p: T = e;` statements in a block become nested `let`; a type ascription
  is dropped, and `_` binds nothing;
* any other syntax is rejected: the case is listed in `unsupported.tsv` with
  the reason, never guessed.

## Output

`certify` prints the answer set, one tuple per line as `(v1 v2 ...)`, sorted and
without duplicates. Exit status: `0` answers printed; `2` usage; `3` the
interpreter returned no answer (malformed input, or a Rust evaluation outside
the totality premise such as division by zero); `4` unreadable input.

## Export directory (`diff.sh`)

`manifest.tsv` has one comparison per line: `mode name input expected oracle`.
`cases/` holds the inputs (`*.sexp`) and expected answer sets (`*.expected`, the
same tuple format). `unsupported.tsv` lists out-of-fragment cases with their
reason; `summary.tsv` the counts.
