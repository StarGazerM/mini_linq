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

`VALUE` is a decimal integer (optionally negative, arbitrary size), `true` /
`false`, a string `(str "..")` or character `(char "..")` (the UTF-8 bytes
of the value between double quotes, `\` escaping `"` and `\`), or an
`Option` value `none` / `(some VALUE)` (the result of a `min` / `max` fold).
Every declared relation must appear in `db` and every tuple must have the
declared width; otherwise `certify` reports no answer. A column with a code
domain holds codes in `db` (the stored database).

## CQ normal form (`theories/CQ.v`)

```
PROGRAM ::= (query (head x ...) (body ITEM ...) (captures CAPTURE ...) [GROUP])
GROUP   ::= (group (valuation x ...) (keys k ...) (aggs AGG ...))   ; cq::group::HeadGroup
AGG     ::= (name KIND) | (name KIND x)        ; KIND ::= count | sum | min | max; the type is dropped
ITEM    ::= (atom R ARG ...)               ; positive atom, ARG ::= (var x) | (lit VALUE) | (closed EXPR)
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
          | (let k (domain "KEY" FN EXPR)) ; A-Domain capture, FN ::= exact | lower | upper
TERM    ::= (var x) | (lit VALUE) | (closed EXPR)
PRED    ::= (cmp OP TERM TERM)             ; OP ::= = | != | < | <= | > | >=
          | (between TERM TERM TERM)       ; inclusive range
          | (in TERM VALUE ...)            ; literal membership
          | (or (PRED ...) (PRED ...) ...) ; disjunction of conjunctions
```

An A-Domain capture `domain k : T in [id] (D) = f(e)` binds `k` to the host's
code of `e` in the domain `D` (`::cq_storage::domain::f`); certify reads the
code from the host name `domain k` (`RustFragment.dslot`). `KEY` is the
text of `D` printed canonically (`Raw.rx_key`, certify.rs `domain_key`:
paths, calls, field accesses, method calls, string and character literals,
no whitespace). A literal at a code-domain column of a positive atom stays in
the Rust normal form (A-DomainLiteral); the encoder writes it as its recorded
exact capture `(closed (var k))` (`cq::literal_code`).

Head names are row variables or capture/parameter names.

With a `group` record (the CQ_NF of a grouped head, normal.rs:236-246) the head
names keys and aggregate results.  Its meaning (`SurfaceConcrete.grouped_nf`,
`Group.ganswers`): the answers of the query with head `valuation ++ extra` are
the distinct valuations, `extra` being the keys and aggregate arguments outside
the valuation (captures: one host value each); they are grouped by the keys,
and each group gives one answer (one answer with no group key at all, also on
empty input).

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
          | (group r (k ...) (AGG ...))                 ; group r by [k, ..] { name : T = KIND(x); .. }
SCOPE   ::= none | (x ...)                 ; recorded `scope[..]`, not meaning
ORIGIN  ::= none | (block (free x ...) (interface x ...) (fallback true|false)
                          (over NAME|none) (domain NAME|none))   ; recorded, not meaning
```

## Rust fragment (`theories/RustFragment.v`)

```
EXPR ::= (var x) | (int N) | (bool true|false) | (str "..") | (char "..")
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
These identity readings are the encoder's, not the verified code's; the
token-text reading (`parser/Raw.v`, section "Token text") defines the same
readings in Rocq:

* `x.to_owned()`, `x.clone()`, `Clone::clone(x)` (also fully qualified as
  `::core::clone::Clone::clone(x)`, as the recursion surface emits it),
  `Some(x).unwrap()`, `std::convert::identity(x)`, `*x` and parentheses
  denote `x`;
* the lossless `From` conversions `i128::from(x)` and `i64::from(x)` denote
  `x` (values are exact integers);
* `x.days_since_epoch()` and `x.scaled()` denote `x`, under premise
  StoredCoefficient (`theories/RustFragment.v`): a `cq_load::Date` or
  `cq_load::Decimal<S>` value is its stored integer (day count, scaled
  coefficient). Only these two method names, with no arguments;
* `i32::MAX`, `i32::MIN`, `i64::MAX`, `i64::MIN`, `u32::MAX`, `u64::MAX`,
  `usize::MAX` and the unsigned `MIN`s become integer literals;
* integer literal suffixes are dropped (`5i64` is `5`);
* `let p: T = e;` statements in a block become nested `let`; a type ascription
  is dropped, and `_` binds nothing;
* any other syntax is rejected: the case is listed in `unsupported.tsv` with
  the reason, never guessed.

## Token text (`parser/`)

`certify ra-validate-tokens CQ_TOKENS RA_TOKENS` reads the two observer
payloads of a real compile directly: the `stringify!` text of the `cq` and the
`relational_plan` boundary (`cargo xtask certify` writes them as
`cq.tokens` and `relational_plan.tokens`). The reading is Rocq code, extracted
with the validator:

1. `parser/Lexer.v`: text to tokens. Whitespace only separates tokens. A
   multi-character operator (`::`, `..=`, `..`, `==`, `!=`, `<=`, `>=`, `&&`,
   `||`) is one token only when its characters are adjacent, as proc-macro2's
   joint spacing that syn requires; `- >` and `->` are both `-` `>`. `r#x` is
   the name `x`. Integer literals are read as their value (decimal, `0x`,
   `0o`, `0b`, `_` separators, an integer-type suffix dropped); string and
   character literals as their value's UTF-8 bytes (escapes decoded); raw
   and byte strings, floats and lifetimes are out of the fragment.
2. `parser/Grammar.vy`: tokens to raw syntax. It follows the syn `Parse`
   impls of `cq-lang-ra`, `cq-syntax` and `cq-lang-cq` on the fragment:
   relation declarations (column types, logical ids, values and host
   declarations are not read; a code domain `in [id] (D)` is read as the
   text of `D`), captures (an A-Domain capture `domain k : T in [id] (D) =
   f(e)` included), every RA′ operator (`group` included: its fold
   types are not read), the CQ query with
   atoms, negations, `where`, `if`, `let`, `for`, `|`/`else` blocks and an
   authored `capture { .. }` clause, and Rust expressions with syn's
   precedence (`||` < `&&` < comparisons < `+ -` < `* / %` < unary
   `- ! *` < method call and call). A `where` predicate is such an
   expression whose comparisons may also be `t in [e, ..]`, `t in lo..hi`
   or `t in lo..=hi` (the lower bound of a range not starting with `[`).
3. `parser/Raw.v`: raw syntax to the certified syntax (`RA.v`,
   `Surface.v`, `RustFragment.v`), with the identity readings listed below
   for the encoder (`lower_expr`, `lower_gen`, `path_constant`,
   `is_identity_call`). RA′ select conditions are split as
   `Theta::push_constraint` does (a one-branch `or` is its conjuncts, `x = y`
   and `x = literal` are equalities); a rename constant naming a variable is
   out of the fragment; the plan's declarations are all but the output
   head's. In the CQ, a capture reference (`let p = capture c`, `if capture
   c`) is out of the fragment; in RA′ it reads as the capture's name, as the
   encoder reads it.

Anything the grammar does not derive is an out-of-fragment syntax error naming
the offending token (exit 3), never a guess.

`certify sequence-validate-tokens` also reads `grade.tokens`, the Sequence
carrier's stack `realization { physical { P } structures { S } sequence { Q } }`
(`grade_text`). `P` reads as the `physical` payload does. `S` and `Q` are
token trees. From `S`, only the `r canon = rows | host | [K];` entries are
read. From `Q`, only the definitions are read, as `Sequence.sterm`
(`Raw.read_sequence`). Sizes, `choose` guards, `output`, `graded`, `evidence`
and `representation` are dropped. A lifetime (`'_`) is an `OTHERLIT` token,
which a token tree accepts.

## Surface CQ (`theories/Surface.v`)

The program as parsed from the `cq` payload, before normalisation.
`certify normalize FILE` prints its CQ_NF (`Normalize.normalize`);
`certify ra-validate-surface FILE RA_FILE` normalises and validates
(exit 0 accepted, 1 rejected, 2 malformed, 3 outside the normaliser's fragment).
The `(db ...)`/`(params ...)` fields are optional here.

```
(surface
  (decls (R c0 c1 ...) ...)                 ; ALL declarations, the head's output included
  (program (squery (rel NAME) (head HARG ...) (body SITEM ...) (captures CAPTURE ...))))
HARG  ::= (name x) | (expr EXPR)            ; bare head name | computed operand (literals too)
                                            ; (the S-expression reader has no aggregate head;
                                            ;  the token text reads one, Surface.SHAgg)
SITEM ::= (atom R SARG ...) | (not R SARG ...)
        | (where SPRED) | (if EXPR) | (let x|_ EXPR) | (for x|_ GEN)
        | (union (SITEM ...) (SITEM ...) ...) | (fallback (SITEM ...) (SITEM ...) ...)
SARG  ::= (name x) | _ | (lit VALUE) | (expr EXPR)   ; bare path | `_` | literal | other Rust
STERM ::= (name x) | (lit VALUE) | (expr EXPR)       ; `where` operand (parentheses stripped)
SPRED ::= (cmp OP STERM STERM)                       ; OP ::= = | != | < | <= | > | >=
        | (in STERM STERM ...)                       ; x in [t, ...]
        | (range STERM STERM STERM) | (range= STERM STERM STERM)   ; x in a..b / a..=b
        | (and SPRED SPRED) | (or SPRED SPRED)
```

Name resolution (query variable or host name), the parser's `where`
normalisations, A-Capture, atom canonicalisation, A-CaptureRef and the head
are done by the verified normaliser, not by the reader.

## Output

`certify` prints the answer set, one tuple per line as `(v1 v2 ...)`, sorted and
without duplicates (an `Option` value as `none` / `(some v)`). Exit status: `0` answers printed; `2` usage; `3` the
interpreter returned no answer (malformed input, or a Rust evaluation outside
the totality premise such as division by zero); `4` unreadable input.

## Export directory (`diff.sh`)

`manifest.tsv` has one comparison per line: `mode name input expected oracle`.
`cases/` holds the inputs (`*.sexp`) and expected answer sets (`*.expected`, the
same tuple format). `unsupported.tsv` lists out-of-fragment cases with their
reason; `summary.tsv` the counts.
