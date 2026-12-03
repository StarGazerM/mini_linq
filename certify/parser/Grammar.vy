(* Grammar of the observer token text at the `relational_plan` (ra_text),
   `cq` (cq_text), `index_requirements` (ix_text) and `physical`
   (physical_text) boundaries: the stringify! of an RA′ / CQ / IX / Physical
   program, lexed by Lexer.v.  It follows the syn Parse impls of
   languages/cq-lang-ra (Program, Plan, Definition, Operator, Output),
   languages/cq-syntax (RelationDecl, Captures, algebra.rs, constraint.rs
   Term/Constraint/Theta), languages/cq-lang-cq (Program, Query, BodyItem,
   Block; a `where` predicate is a Rust expression whose comparisons may also
   be memberships, as constraint.rs parse_where reads it),
   languages/cq-lang-ix (Program, IndexDefinition, IndexRequirement, Supply)
   and languages/cq-lang-physical (Program, Body, Definition, Mode, Operator,
   Union, Keyed, Choice), restricted to the certified fragment.  Rust
   expressions follow syn's precedence for the operators of the fragment.
   Anything else is a syntax error, reported as out of fragment.

   Built with `menhir --coq`: the generated parser is checked by MenhirLib's
   validators (LR(1), no conflicts; soundness, completeness, unambiguity).
   Semantic actions only build the raw syntax of Raw.v. *)

%{
From Stdlib Require Import List String ZArith.
Import ListNotations.
From MiniLinq Require Import Relational RustFragment.
From MiniLinq Require RA IX Physical.
From MiniLinqParser Require Import Raw.
%}

%token<string> IDENT
%token<Z> INT
%token<string> STR CHAR
%token OTHERLIT KEYWORD OTHERPUNCT
%token SEMI COMMA COLON COLON2 EQ EQEQ NE LT LE GT GE PLUS MINUS STAR SLASH PERCENT BANG
%token ANDAND OROR PIPE AMP DOT DOTDOT DOTDOTEQ AT POUND UNDERSCORE
%token LPAREN RPAREN LBRACK RBRACK LBRACE RBRACE EOF
%token AS ELSE FALSE FOR IF IN LET MUT PUB STRUCT TRUE WHERE
%token RELATIONAL RELATION CAPTURE RENAME CONSTANTS UNIT NATURAL_JOIN SEMIJOIN WITH PROJECT KEEP
%token SELECT GUARD BIND SCOPE UNION BLOCK FREE INTERFACE FALLBACK OVER DOMAIN ANTI OUTPUT
%token BETWEEN AND OR
%token PHYSICAL INDEXES RETURN CONST STREAM PIPE_KW CANON EXISTS PROBE MERGE SEMI_KW POINT RANGE
%token FIRST SMALLEST EAGER LAZY ANY ALL FUSED CONSUMER CANONICAL DEDUP DECLARED_EVIDENCE GROUP BY

%start<rplan> ra_text
%start<rquery> cq_text
%start<rix> ix_text
%start<rphys> physical_text
%start<rgrade> grade_text

%type<string> name
%type<list string> names names1
%type<unit> tok_plain ty_tok tt tts group ty_item ty_items angle_item angle_items rest_item decl_rest
%type<unit> ty_annot vis evidence
%type<list rdecl> decls
%type<rdecl> decl
%type<list (string * option rx)> columns
%type<string * option rx> column
%type<unit> dom_id col_preds col_pred bound
%type<list rcapture> captures cap_items
%type<rcapture> cap_item
%type<bool * rx> cap_value
%type<bool> cap_flag for_flag
%type<rpat> pat
%type<list rpat> cparams
%type<list (string * rop)> defs
%type<rop> op
%type<list (string * string)> mappings
%type<string * string> mapping
%type<list (string * rterm)> constants consts
%type<string * rterm> const
%type<option (list string)> scope
%type<option RA.origin> origin
%type<option string> over domain
%type<list rconstraint> theta conj_body
%type<rconstraint> cons atomic
%type<list (list rconstraint)> disj
%type<list rconstraint> conj
%type<rterm> term
%type<value> lit
%type<list value> lits
%type<comparison> rel_cmp rust_cmp
%type<rx> expr closure range_e or_e and_e cmp_e add_e mul_e unary_e postfix_e primary block dom_expr
%type<rx> add_nb mul_nb unary_nb postfix_nb primary_nb
%type<list (rpat * rx)> stmts
%type<list rx> exprs
%type<bool * list string> path
%type<list ritem> items1
%type<ritem> item
%type<list rx> atom_args
%type<string * list rx> atom
%type<list (list ritem)> union_branches fallback_branches
%type<list ritem> branch
%type<string * list rx> head
%type<rplan> ra_body
%type<rop> shared_op
%type<list IX.demand> ixdefs
%type<IX.demand> ixdef
%type<list Z> ints
%type<IX.supply> supply
%type<bool> facts canon_flag dedup_flag
%type<list (string * (Physical.mode * bool * rpop))> pdefs pdefs_tail
%type<Physical.mode * bool * rpop> pdef
%type<Physical.mode> mode
%type<rpop> pop
%type<rkeyed> keyed
%type<option Physical.choice> choice
%type<Physical.witness> witness
%type<list string> union_tail
%type<string> name_base name_nc name_ret name_u0 name_u1
%type<list (string * string * list rx)> gaggs
%type<string * string * list rx> gagg
%type<rphys> physical_body
%type<rtt> vtt
%type<list rtt> vtts

%%

(* ------------------------------------------------------------------ *)
(* RA′: Program ::= "relational" "{" RelationDecl* Captures Definition* Output "}" *)

ra_text:
| ra_body EOF { $1 }

ra_body:
| RELATIONAL LBRACE decls captures defs OUTPUT name AS name LPAREN exprs RPAREN SEMI RBRACE
    { RPlan (map rdecl_decl $3) $4 $5 $7 $9 $11 }

defs:
|               { [] }
| name EQ op SEMI defs { ($1, $3) :: $5 }

(* Unit, Rename, Select, Guard, Bind and Project: syntax shared by RA′ and
   Physical (cq_syntax::algebra). *)
shared_op:
| UNIT                                         { OUnit }
| RENAME name LBRACE mappings RBRACE constants { ORename $2 $4 $6 }
| PROJECT name KEEP LBRACE names RBRACE        { OProject $2 $5 }
| SELECT name IF LPAREN theta RPAREN           { OSelect $2 $5 }
| GUARD name IF cap_flag LPAREN expr RPAREN scope
    { OGuard $2 $4 $6 $8 }
| BIND name WITH for_flag pat ty_annot EQ cap_flag LPAREN expr RPAREN scope
    { OBind $2 $4 $5 $8 $10 $12 }
| GROUP name BY LBRACK names RBRACK LBRACE gaggs RBRACE
    { OGroup $2 $5 $8 }

(* AggregateBinding ::= Ident ":" Type "=" Kind "(" [Expr] ")" ";"
   (cq_syntax::algebra::Group, algebra.rs:31-122); the type is not read. *)
gaggs:
|            { [] }
| gagg gaggs { $1 :: $2 }

gagg:
| name COLON ty_items EQ name LPAREN exprs RPAREN SEMI { ($1, $5, $7) }

op:
| shared_op                                    { $1 }
| NATURAL_JOIN name WITH name                  { ONaturalJoin $2 $4 }
| SEMIJOIN name WITH name                      { OSemijoin $2 $4 }
| UNION names1 origin                          { OUnion $2 $3 }
| ANTI LBRACK names RBRACK name COMMA name     { OAnti $3 $5 $7 }

(* ------------------------------------------------------------------ *)
(* IX: Program ::= ra::Program "indexes" "{" [IndexDefinition (";" IndexDefinition)* [";"]] "}"
       IndexDefinition ::= Ident "=" "@" Ident "[" Column,* "]" ("stream" | "const" | "range") *)

ix_text:
| ra_body INDEXES LBRACE ixdefs RBRACE EOF { RIx $1 $4 }

ixdefs:
|                   { [] }
| ixdef             { [$1] }
| ixdef SEMI ixdefs { $1 :: $3 }

ixdef:
| name EQ AT name LBRACK ints RBRACK supply { IX.Demand $1 $4 $6 $8 }

ints:
|                { [] }
| INT            { [$1] }
| INT COMMA ints { $1 :: $3 }

supply:
| STREAM { IX.Stream }
| CONST  { IX.Const }
| RANGE  { IX.Range }

(* ------------------------------------------------------------------ *)
(* Physical: Program ::= "physical" "{" RelationDecl* Captures Fact* Definition*
                         "return" ["canon"] ["dedup"] Ident "as" Atom ";" "}"
   syn peeks the contextual keywords first (Body::parse, Option<kw::_>,
   parse_witness, parse_choice), so a name where the keyword is peeked is
   never that keyword: the first definition is not named `consumer`, the
   returned result not `canon`/`dedup`, a union's first operand not
   `any`/`all`/`fused`, and after a witness not `fused`. *)

physical_text:
| physical_body EOF { $1 }

physical_body:
| PHYSICAL LBRACE decls captures facts pdefs RETURN canon_flag dedup_flag name_ret
    AS name LPAREN exprs RPAREN SEMI RBRACE
    { RPhys (map rdecl_decl $3) $4 $5 $6 $8 $9 $10 $12 $14 }

(* The `grade` observation: the Sequence carrier's complete stack
   `realization { physical { P } structures { S } sequence { Q } }`
   (facade/cq-stage/src/realization.rs:293-300).  Physical is read as at
   the `physical` boundary; Structures and Sequence are token trees, read by
   Raw.read_structures / Raw.read_sequence (their keywords are contextual:
   syn reads a constructor spelling at a term boundary as a reference). *)
grade_text:
| name LBRACE PHYSICAL LBRACE physical_body RBRACE name LBRACE vtts RBRACE name LBRACE vtts RBRACE RBRACE EOF
    { RGrade $1 $5 $7 $9 $11 $13 }

vtts:
|          { [] }
| vtt vtts { $1 :: $2 }

vtt:
| name { TId $1 }
| INT { TInt $1 }
| LPAREN vtts RPAREN { TG "(" $2 }
| LBRACK vtts RBRACK { TG "[" $2 }
| LBRACE vtts RBRACE { TG "{" $2 }
| SEMI { TP ";" } | COMMA { TP "," } | EQ { TP "=" } | LT { TP "<" } | GT { TP ">" }
| PLUS { TP "+" } | DOT { TP "." } | AT { TP "@" } | COLON { TP ":" } | COLON2 { TP "::" }
| MINUS { TP "-" } | STAR { TP "*" } | AMP { TP "&" } | POUND { TP "#" } | BANG { TP "!" }
| EQEQ { TP "==" } | NE { TP "!=" } | LE { TP "<=" } | GE { TP ">=" } | SLASH { TP "/" }
| PERCENT { TP "%" } | ANDAND { TP "&&" } | OROR { TP "||" } | PIPE { TP "|" }
| DOTDOT { TP ".." } | DOTDOTEQ { TP "..=" } | UNDERSCORE { TP "_" }
| AS { TId "as" } | ELSE { TId "else" } | FALSE { TId "false" } | FOR { TId "for" }
| IF { TId "if" } | IN { TId "in" } | LET { TId "let" } | MUT { TId "mut" } | PUB { TId "pub" }
| STRUCT { TId "struct" } | TRUE { TId "true" } | WHERE { TId "where" }
| RELATION { TId "relation" } | CAPTURE { TId "capture" } | OUTPUT { TId "output" }
| RETURN { TId "return" } | CONST { TId "const" } | DECLARED_EVIDENCE { TId "declared_evidence" }
| STR { TO } | CHAR { TO } | OTHERLIT { TO } | KEYWORD { TO } | OTHERPUNCT { TO }

(* Fact ::= "consumer" "canonical" ";" (a second one is a syn error). *)
facts:
|                          { false }
| CONSUMER CANONICAL SEMI  { true }

pdefs:
|                          { [] }
| name_nc pdef pdefs_tail  { ($1, $2) :: $3 }

pdefs_tail:
|                          { [] }
| name pdef pdefs_tail     { ($1, $2) :: $3 }

(* Definition ::= Ident "=" Mode ["canon"] Operator ";" *)
pdef:
| EQ mode canon_flag pop SEMI { ($2, $3, $4) }

mode:
| PIPE_KW { Physical.Pipe }
| LET     { Physical.Let }
| EXISTS  { Physical.Exists }

canon_flag:
|       { false }
| CANON { true }

dedup_flag:
|       { false }
| DEDUP { true }

pop:
| shared_op                                  { PShared $1 }
| POINT SELECT name IF LPAREN theta RPAREN   { PRead Physical.Point $3 $6 }
| RANGE SELECT name IF LPAREN theta RPAREN   { PRead Physical.Range $3 $6 }
| PROBE keyed                                { PKeyed KProbe $2 }
| MERGE keyed                                { PKeyed KMerge $2 }
| SEMI_KW keyed                              { PKeyed KSemi $2 }
| ANTI keyed                                 { PKeyed KAnti $2 }
| UNION name_u0 union_tail origin            { PUnion None false ($2 :: $3) $4 }
| UNION witness name_u1 union_tail origin    { PUnion (Some $2) false ($3 :: $4) $5 }
| UNION FUSED name union_tail origin         { PUnion None true ($3 :: $4) $5 }
| UNION witness FUSED name union_tail origin { PUnion (Some $2) true ($4 :: $5) $6 }

witness:
| ANY { Physical.Any }
| ALL { Physical.All }

(* CommaList::parse_separated_nonempty: no trailing comma. *)
union_tail:
|                        { [] }
| COMMA name union_tail  { $2 :: $3 }

(* Keyed ::= [Choice] "[" Ident,* "]" Ident "," Ident *)
keyed:
| choice LBRACK names RBRACK name COMMA name { RKeyed $1 $3 $5 $7 }

choice:
|          { None }
| FIRST    { Some Physical.First }
| SMALLEST { Some Physical.Smallest }
| EAGER    { Some Physical.Eager }
| LAZY     { Some Physical.Lazy }

cap_flag:
|         { false }
| CAPTURE { true }

for_flag:
|     { false }
| FOR { true }

scope:
|                            { None }
| SCOPE LBRACK names RBRACK  { Some $3 }

origin:
|  { None }
| BLOCK FREE LBRACK names RBRACK INTERFACE LBRACK names RBRACK FALLBACK over domain
    { Some (RA.Origin $4 $8 true $11 $12) }
| BLOCK FREE LBRACK names RBRACK INTERFACE LBRACK names RBRACK over domain
    { Some (RA.Origin $4 $8 false $10 $11) }

over:
|           { None }
| OVER name { Some $2 }

domain:
|             { None }
| DOMAIN name { Some $2 }

mappings:
|                         { [] }
| mapping                 { [$1] }
| mapping COMMA mappings  { $1 :: $3 }

mapping:
| name MINUS GT name { ($1, $4) }

constants:
|                                  { [] }
| CONSTANTS LBRACE consts RBRACE   { $3 }

consts:
|                    { [] }
| const              { [$1] }
| const COMMA consts { $1 :: $3 }

const:
| name EQ term { ($1, $3) }

(* Theta: conjunction of constraints, `,`-separated, trailing `,` allowed. *)
theta:
|                  { [] }
| cons             { [$1] }
| cons COMMA theta { $1 :: $3 }

(* Constraint::parse: a parenthesised disjunction of conjunctions, or atomic. *)
cons:
| atomic { $1 }
| disj   { Or $1 }

disj:
| conj         { [$1] }
| conj OR disj { $1 :: $3 }

conj:
| LPAREN conj_body RPAREN { $2 }

conj_body:
| cons               { [$1] }
| cons AND conj_body { $1 :: $3 }

atomic:
| term BETWEEN term AND term   { Between $1 $3 $5 }
| term IN LBRACE lits RBRACE   { Member $1 $4 }
| term rel_cmp term            { Compare $1 $2 $3 }

(* Term::parse: `@(e)`, an identifier, or a literal (`-` numeric literal). *)
term:
| AT LPAREN expr RPAREN { TClosed $3 }
| name                  { TVar $1 }
| lit                   { TLit $1 }

lit:
| INT       { VInt $1 }
| MINUS INT { VInt (Z.opp $2) }
| TRUE      { VBool true }
| FALSE     { VBool false }
| STR       { VStr $1 }
| CHAR      { VChar $1 }

lits:
| lit            { [$1] }
| lit COMMA      { [$1] }
| lit COMMA lits { $1 :: $3 }

(* Comparison::parse; Rust `==` is rejected in relational syntax. *)
rel_cmp:
| EQ { CEq }
| NE { CNe }
| LT { CLt }
| LE { CLe }
| GT { CGt }
| GE { CGe }

(* ------------------------------------------------------------------ *)
(* CQ: Program ::= Vis "struct" Ident ";" RelationDecl* Query
       Query   ::= Atom ":-" BodyItem ("," BodyItem)* Captures ";"      *)

cq_text:
| vis STRUCT name SEMI evidence decls head COLON MINUS items1 captures SEMI EOF
    { RQuery (map rdecl_decl $6) (fst $7) (snd $7) $10 $11 (map rdecl_doms $6) }

(* `declared_evidence "<JSON>" { .. }` (cq_syntax::declared_evidence,
   parse_optional): recorded dataset evidence, which has no meaning
   (ir_vo.tex:250-253); it is not read. *)
evidence:
|                                               { tt }
| DECLARED_EVIDENCE STR LBRACE tts RBRACE       { tt }

vis:
|                         { tt }
| PUB                     { tt }
| PUB LPAREN tts RPAREN   { tt }

head:
| name LPAREN exprs RPAREN { ($1, $3) }

items1:
| item              { [$1] }
| item COMMA items1 { $1 :: $3 }

item:
| atom                         { IAtom (fst $1) (snd $1) }
| BANG atom                    { INeg (fst $2) (snd $2) }
| WHERE expr                   { IWhere $2 }
| IF expr                      { IIf $2 }
| LET pat ty_annot EQ expr     { ILet $2 $5 }
| FOR pat ty_annot IN expr     { IFor $2 $5 }
| branch PIPE union_branches   { IUnion ($1 :: $3) }
| branch ELSE fallback_branches { IFallback ($1 :: $3) }

atom:
| name LPAREN atom_args RPAREN { ($1, $3) }

atom_args:
| exprs { $1 }

branch:
| LBRACE items1 RBRACE { $2 }

union_branches:
| branch                      { [$1] }
| branch PIPE union_branches  { $1 :: $3 }

fallback_branches:
| branch                         { [$1] }
| branch ELSE fallback_branches  { $1 :: $3 }

(* ------------------------------------------------------------------ *)
(* Shared: declarations and captures *)

decls:
|             { [] }
| decl decls  { $1 :: $2 }

(* RelationDecl: the value `= (e)` and host declarations are not read. *)
decl:
| RELATION name LPAREN columns RPAREN decl_rest SEMI { ($2, $4) }

(* A column refinement `where [id] p, ..` (ir_cq.tex, IF-Refine) is not
   read: its first predicate is part of the column's type tokens, and later
   predicates follow the column as [col_preds], before the column's code
   domain. Relation predicates `where key(..), ..` are part of
   [decl_rest]. *)
columns:
|                                      { [] }
| column                               { [$1] }
| column COMMA columns                 { $1 :: $3 }
| column COMMA col_preds               { [$1] }
| column COMMA col_preds COMMA columns { $1 :: $5 }
| column COMMA col_preds IN dom_id LPAREN dom_expr RPAREN
    { [(fst $1, Some $7)] }
| column COMMA col_preds IN dom_id LPAREN dom_expr RPAREN COMMA columns
    { (fst $1, Some $7) :: $10 }

col_preds:
| col_pred                 { tt }
| col_preds COMMA col_pred { tt }

(* `lo..hi`, `lo..=hi`, `unordered` or `eq(P)`. *)
col_pred:
| bound DOTDOT bound   { tt }
| bound DOTDOTEQ bound { tt }
| IDENT                { tt }
| IDENT group          { tt }

bound:
| INT       { tt }
| MINUS INT { tt }

(* ColumnDecl: the type and its logical id are not read; a code domain
   `in [id] (D)` (ir_cq.tex:11, 29-32) is read as its expression [D]. *)
column:
| name COLON ty_items                                { ($1, None) }
| name COLON ty_items IN dom_id LPAREN dom_expr RPAREN   { ($1, Some $7) }

(* The domain's interned id ([cq_syntax::CodeDomain], optional): not read. *)
dom_id:
|                     { tt }
| LBRACK INT RBRACK   { tt }

(* A code domain's expression [D]: a path, a call of a path, a field access
   or a method call on one, a string or character literal (the field
   access is read only here, where no `(` can follow it). *)
dom_expr:
| path                                     { XPath (fst $1) (snd $1) }
| path LPAREN exprs RPAREN                 { XCall (XPath (fst $1) (snd $1)) $3 }
| STR                                      { XStr $1 }
| CHAR                                     { XChar $1 }
| dom_expr DOT name                        { XField $1 $3 }
| dom_expr DOT name LPAREN exprs RPAREN    { XMethod $1 $3 $5 }

decl_rest:
|                     { tt }
| rest_item decl_rest { tt }

rest_item:
| tok_plain { tt } | COMMA { tt } | LT { tt } | GT { tt } | EQ { tt } | group { tt }

captures:
|                                 { [] }
| CAPTURE LBRACE cap_items RBRACE { $3 }

cap_items:
|                         { [] }
| cap_item SEMI cap_items { $1 :: $3 }

cap_item:
| LET pat ty_annot EQ cap_value { RCapLet $2 (fst $5) (snd $5) }
| IF cap_value                  { RCapIf (fst $2) (snd $2) }
| DOMAIN name COLON ty_items IN dom_id LPAREN dom_expr RPAREN EQ name LPAREN expr RPAREN
    { RCapDomain $2 $8 $11 $13 }

(* IF-Capture `capture c`: exactly one capture binder. *)
cap_value:
| expr          { (false, $1) }
| CAPTURE name  { (true, XPath false [$2]) }

pat:
| name       { PName $1 }
| MUT name   { PName $2 }
| UNDERSCORE { PWild }

ty_annot:
|                { tt }
| COLON ty_items { tt }

(* A Rust type, not read: tokens up to `,` `;` `=` `in` or a closing
   delimiter, with `<..>` nesting. *)
ty_items:
| ty_item          { tt }
| ty_item ty_items { tt }

ty_item:
| ty_tok                { tt }
| group                 { tt }
| LT angle_items GT     { tt }

angle_items:
|                         { tt }
| angle_item angle_items  { tt }

angle_item:
| ty_tok { tt } | IN { tt } | COMMA { tt } | EQ { tt } | SEMI { tt } | group { tt }
| LT angle_items GT { tt }

group:
| LPAREN tts RPAREN { tt }
| LBRACK tts RBRACK { tt }
| LBRACE tts RBRACE { tt }

tts:
|        { tt }
| tt tts { tt }

tt:
| tok_plain { tt } | COMMA { tt } | SEMI { tt } | LT { tt } | GT { tt } | EQ { tt } | group { tt }

tok_plain:
| ty_tok { tt } | IN { tt }

ty_tok:
| IDENT { tt } | INT { tt } | STR { tt } | CHAR { tt } | OTHERLIT { tt } | KEYWORD { tt } | OTHERPUNCT { tt }
| COLON { tt } | COLON2 { tt } | EQEQ { tt } | NE { tt } | LE { tt } | GE { tt }
| PLUS { tt } | MINUS { tt } | STAR { tt } | SLASH { tt } | PERCENT { tt } | BANG { tt }
| ANDAND { tt } | OROR { tt } | PIPE { tt } | AMP { tt } | DOT { tt } | DOTDOT { tt }
| DOTDOTEQ { tt } | AT { tt } | POUND { tt } | UNDERSCORE { tt }
| AS { tt } | ELSE { tt } | FALSE { tt } | FOR { tt } | LET { tt } | MUT { tt }
| PUB { tt } | STRUCT { tt } | TRUE { tt } | WHERE { tt } | IF { tt }
| RELATIONAL { tt } | RELATION { tt } | CAPTURE { tt } | RENAME { tt } | CONSTANTS { tt }
| UNIT { tt } | NATURAL_JOIN { tt } | SEMIJOIN { tt } | WITH { tt } | PROJECT { tt }
| KEEP { tt } | SELECT { tt } | GUARD { tt } | BIND { tt } | SCOPE { tt } | UNION { tt }
| BLOCK { tt } | FREE { tt } | INTERFACE { tt } | FALLBACK { tt } | OVER { tt }
| DOMAIN { tt } | ANTI { tt } | OUTPUT { tt } | BETWEEN { tt } | AND { tt } | OR { tt }
| PHYSICAL { tt } | INDEXES { tt } | RETURN { tt } | CONST { tt } | STREAM { tt }
| PIPE_KW { tt } | CANON { tt } | EXISTS { tt } | PROBE { tt } | MERGE { tt } | SEMI_KW { tt }
| POINT { tt } | RANGE { tt } | FIRST { tt } | SMALLEST { tt } | EAGER { tt } | LAZY { tt }
| ANY { tt } | ALL { tt } | FUSED { tt } | CONSUMER { tt } | CANONICAL { tt } | DEDUP { tt }
| DECLARED_EVIDENCE { tt } | GROUP { tt } | BY { tt }

(* Identifiers: syn's Ident accepts the languages' contextual keywords;
   `relation`, `capture` and `output` delimit lists and are not names here.
   [name_base] is every name but the Physical keywords that syn peeks before
   a name (see physical_text).  `declared_evidence` is peeked after the
   CQ's `struct` declaration and is not a name. *)
name_base:
| IDENT { $1 }
| RELATIONAL { "relational"%string } | RENAME { "rename"%string }
| CONSTANTS { "constants"%string } | UNIT { "unit"%string }
| NATURAL_JOIN { "natural_join"%string } | SEMIJOIN { "semijoin"%string }
| WITH { "with"%string } | PROJECT { "project"%string } | KEEP { "keep"%string }
| SELECT { "select"%string } | GUARD { "guard"%string } | BIND { "bind"%string }
| SCOPE { "scope"%string } | UNION { "union"%string } | BLOCK { "block"%string }
| FREE { "free"%string } | INTERFACE { "interface"%string } | FALLBACK { "fallback"%string }
| OVER { "over"%string } | DOMAIN { "domain"%string } | ANTI { "anti"%string }
| BETWEEN { "between"%string } | AND { "and"%string } | OR { "or"%string }
| PHYSICAL { "physical"%string } | INDEXES { "indexes"%string } | STREAM { "stream"%string }
| PIPE_KW { "pipe"%string } | EXISTS { "exists"%string } | PROBE { "probe"%string }
| MERGE { "merge"%string } | SEMI_KW { "semi"%string } | POINT { "point"%string }
| RANGE { "range"%string } | FIRST { "first"%string } | SMALLEST { "smallest"%string }
| EAGER { "eager"%string } | LAZY { "lazy"%string } | CANONICAL { "canonical"%string }
| GROUP { "group"%string } | BY { "by"%string }

name:
| name_base { $1 }
| ANY { "any"%string } | ALL { "all"%string } | FUSED { "fused"%string }
| CANON { "canon"%string } | DEDUP { "dedup"%string } | CONSUMER { "consumer"%string }

(* The first Physical definition. *)
name_nc:
| name_base { $1 }
| ANY { "any"%string } | ALL { "all"%string } | FUSED { "fused"%string }
| CANON { "canon"%string } | DEDUP { "dedup"%string }

(* The returned Physical result. *)
name_ret:
| name_base { $1 }
| ANY { "any"%string } | ALL { "all"%string } | FUSED { "fused"%string }
| CONSUMER { "consumer"%string }

(* A union's first operand without a witness or `fused`. *)
name_u0:
| name_base { $1 }
| CANON { "canon"%string } | DEDUP { "dedup"%string } | CONSUMER { "consumer"%string }

(* A union's first operand after a witness, without `fused`. *)
name_u1:
| name_u0 { $1 }
| ANY { "any"%string } | ALL { "all"%string }

names:
|                   { [] }
| name              { [$1] }
| name COMMA names  { $1 :: $3 }

names1:
| name               { [$1] }
| name COMMA names1  { $1 :: $3 }

(* ------------------------------------------------------------------ *)
(* Rust expressions (syn precedence): closure < range < || < && <
   comparison (non-associative) < + - < * / % < unary < postfix. *)

expr:
| range_e { $1 }
| closure { $1 }

closure:
| PIPE cparams PIPE expr { XClosure $2 $4 }

cparams:
| pat               { [$1] }
| pat COMMA cparams { $1 :: $3 }

range_e:
| or_e                  { $1 }
| or_e DOTDOT or_e      { XRange $1 $3 false }
| or_e DOTDOTEQ or_e    { XRange $1 $3 true }

or_e:
| and_e            { $1 }
| or_e OROR and_e  { XBinary BOr $1 $3 }

and_e:
| cmp_e              { $1 }
| and_e ANDAND cmp_e { XBinary BAnd $1 $3 }

(* `t in [e, ..]`, `t in lo..hi`, `t in lo..=hi`: relational membership of
   CQ's `where` (not Rust; Raw.v reads it only in a `where` predicate). *)
cmp_e:
| add_e                          { $1 }
| add_e rust_cmp add_e           { XBinary (BCmp $2) $1 $3 }
| add_e IN LBRACK exprs RBRACK   { XIn $1 $4 }
| add_e IN add_nb DOTDOT add_e   { XInRange $1 $3 $5 false }
| add_e IN add_nb DOTDOTEQ add_e { XInRange $1 $3 $5 true }

rust_cmp:
| EQEQ { CEq }
| NE   { CNe }
| LT   { CLt }
| LE   { CLe }
| GT   { CGt }
| GE   { CGe }

add_e:
| mul_e              { $1 }
| add_e PLUS mul_e   { XBinary (BArith Add) $1 $3 }
| add_e MINUS mul_e  { XBinary (BArith Sub) $1 $3 }

mul_e:
| unary_e                 { $1 }
| mul_e STAR unary_e      { XBinary (BArith Mul) $1 $3 }
| mul_e SLASH unary_e     { XBinary (BArith Div) $1 $3 }
| mul_e PERCENT unary_e   { XBinary (BArith Rem) $1 $3 }

unary_e:
| postfix_e       { $1 }
| MINUS unary_e   { XUnary UNeg $2 }
| BANG unary_e    { XUnary UNot $2 }
| STAR unary_e    { XUnary UDeref $2 }

postfix_e:
| primary                                    { $1 }
| postfix_e DOT name LPAREN exprs RPAREN     { XMethod $1 $3 $5 }
| postfix_e LPAREN exprs RPAREN              { XCall $1 $3 }

primary:
| INT                              { XInt $1 }
| STR                              { XStr $1 }
| CHAR                             { XChar $1 }
| TRUE                             { XBool true }
| FALSE                            { XBool false }
| UNDERSCORE                       { XWild }
| path                             { XPath (fst $1) (snd $1) }
| path BANG LBRACK exprs RBRACK    { XMacro (fst $1) (snd $1) $4 }
| path BANG LPAREN exprs RPAREN    { XMacro (fst $1) (snd $1) $4 }
| path BANG LBRACE exprs RBRACE    { XMacro (fst $1) (snd $1) $4 }
| LPAREN expr RPAREN               { XParen $2 }
| LBRACK exprs RBRACK              { XArray $2 }
| block                            { $1 }

(* The lower bound of a membership range does not begin with `[`, so that
   `t in [..]` is a list (the same expressions, without that start). *)
add_nb:
| mul_nb              { $1 }
| add_nb PLUS mul_e   { XBinary (BArith Add) $1 $3 }
| add_nb MINUS mul_e  { XBinary (BArith Sub) $1 $3 }

mul_nb:
| unary_nb                 { $1 }
| mul_nb STAR unary_e      { XBinary (BArith Mul) $1 $3 }
| mul_nb SLASH unary_e     { XBinary (BArith Div) $1 $3 }
| mul_nb PERCENT unary_e   { XBinary (BArith Rem) $1 $3 }

unary_nb:
| postfix_nb      { $1 }
| MINUS unary_e   { XUnary UNeg $2 }
| BANG unary_e    { XUnary UNot $2 }
| STAR unary_e    { XUnary UDeref $2 }

postfix_nb:
| primary_nb                                 { $1 }
| postfix_nb DOT name LPAREN exprs RPAREN    { XMethod $1 $3 $5 }
| postfix_nb LPAREN exprs RPAREN             { XCall $1 $3 }

primary_nb:
| INT                              { XInt $1 }
| STR                              { XStr $1 }
| CHAR                             { XChar $1 }
| TRUE                             { XBool true }
| FALSE                            { XBool false }
| UNDERSCORE                       { XWild }
| path                             { XPath (fst $1) (snd $1) }
| path BANG LBRACK exprs RBRACK    { XMacro (fst $1) (snd $1) $4 }
| path BANG LPAREN exprs RPAREN    { XMacro (fst $1) (snd $1) $4 }
| path BANG LBRACE exprs RBRACE    { XMacro (fst $1) (snd $1) $4 }
| LPAREN expr RPAREN               { XParen $2 }
| block                            { $1 }

block:
| LBRACE stmts expr RBRACE { XBlock $2 $3 }

stmts:
|                                    { [] }
| LET pat ty_annot EQ expr SEMI stmts { ($2, $5) :: $7 }

path:
| name               { (false, [$1]) }
| COLON2 name        { (true, [$2]) }
| path COLON2 name   { (fst $1, app (snd $1) [$3]) }

exprs:
|                  { [] }
| expr             { [$1] }
| expr COMMA exprs { $1 :: $3 }
