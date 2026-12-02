(** * Surface CQ: the program observed at the [cq] boundary, before normalisation

    Syntax mirrors [cq::Program] as parsed from the [cq] payload, i.e. after
    raw-token surface expansion and before [cq::normal::normalize]
    ([languages/cq-lang-cq/src/lib.rs:43-59, 138-150, 215-245]):

    | Rocq                 | Rust / spec                                                    |
    |----------------------|----------------------------------------------------------------|
    | [SAtom R args]       | [BodyItem::Positive]; [Arg ::= x | _ | Expr] (ir_cq.tex:18)      |
    | [SNeg R args]        | [BodyItem::Negation] [!R(..)]; [NegArg] (ir_cq.tex:16)         |
    | [SWhere p]           | [where P], the relational grammar of ir_cq.tex:120-126         |
    | [SIf e]              | [if e] (ir_cq.tex:15)                                          |
    | [SLet x e]           | [let p [: T] = e], [p] one identifier ([Some x]) or [_] ([None]) |
    | [SFor x e]           | [for p [: T] in e], same patterns                              |
    | [SBlock k bs]        | [Block] ([|] union, [else] fallback; ir_cq.tex:19)             |

    A query has a head relation, head arguments ([x] or a computed [Expr],
    ir_cq.tex:13), a body and the authored [capture { .. }] clause
    ([scaptures]; ir_cq.tex:184-198).  A program has all relation
    declarations in written order, the output declaration included
    ([sinputs] drops the one named by the head, as [Program::inputs],
    lib.rs:118-122).

    Argument classification follows the Rust parser: [SAName x] is exactly a
    bare single-segment path ([cq_syntax::rust::variable], rust.rs:58-63);
    [SALit] is [cq_syntax::equality::literal] (equality.rs:58-71); any other
    argument is a Rust expression [SAExpr].  In [where], operands are read as
    [cq_syntax::constraint::source_term] does (constraint.rs:299-314): a bare
    name [SName], a literal [SLit], or another Rust expression [SExpr].

    Out of this syntax (rejected before Rocq): aggregation ([agg], [group]),
    unexpanded [name!{..}] extensions, capture references
    ([let p = capture c], [if capture c]), destructuring patterns, A-Domain
    captures, non-integer literals, Rust outside [RustFragment.v].

    ** Denotation (denotation.tex:36-79, 141-162; ir_cq.tex:59-70, 128-160)

    As for CQ_NF ([CQ.v]): a set of rows is a predicate, a clause is a Kleisli
    arrow, the body is composed in written order from the unit row and the
    head is applied last.  A name is read in the lexical environment [env h
    rho]: the row first, then the host names (captures and the enclosing Rust
    parameters).  This is the scope resolution of ir_cq.tex:59-63 and
    lib.rs:160-171 ([Bare single-segment paths bind logical variables], an
    enclosing value is a host parameter) read dynamically; on programs the
    Rust contract accepts the two coincide, and [Normalize] checks every
    resolution it relies on.

    - Atom (denotation.tex:29-33, ir_cq.tex:59-70): one tuple of [R] is
      matched simultaneously: bare names bind or compare (a repeated name
      compares with its first binding), literals restrict, [_] is free, and a
      computed argument restricts its column to its value in the incoming
      environment plus all bare binders of this atom ([CQ-Atom]).
    - Negation (guards.tex:87-96): [{rho}] when no tuple matches; a name
      reads the environment, a literal compares, [_] matches anything.
    - [where] (denotation.tex:40-57): [x op t] by representation
      equality/order; [x in [t, ..]] is a disjunction of equalities (empty: no
      row); [x in a..b] is [v(a) <= x < v(b)], [a..=b] replaces the last [<]
      by [<=]; [&&]/[||] are classical.  A closed operand is its value in the
      environment (it reads no row name when it is closed).
    - [if], [let], [for] (denotation.tex:58-79): a guard keeps [rho] when the
      Rust test is [true]; [let] extends [rho] with the value ([_] binds
      nothing); [for] yields one extension per generated value.
    - Blocks (denotation.tex:141-162): as [CQ.Block]: branch rows are projected
      to the incoming names plus I, the names bound in every branch.
    - Captures run once on the host from [params]; a false [if] capture
      empties the answer (IF-Capture, ir_cq.tex:198). *)

From Stdlib Require Import List String Bool.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational.
From MiniLinq Require CQ.

Inductive sterm (V Rust : Type) : Type :=
| SName (x : string)
| SLit (v : V)
| SExpr (e : Rust).
Arguments SName {V Rust} x.
Arguments SLit {V Rust} v.
Arguments SExpr {V Rust} e.

(** The [where] grammar of ir_cq.tex:120-126. *)
Inductive spred (V Rust : Type) : Type :=
| SCmp (l : sterm V Rust) (c : comparison) (r : sterm V Rust)
| SIn (t : sterm V Rust) (ts : list (sterm V Rust))
| SRange (t lo hi : sterm V Rust) (inclusive : bool)
| SAnd (p q : spred V Rust)
| SOr (p q : spred V Rust).
Arguments SCmp {V Rust} l c r.
Arguments SIn {V Rust} t ts.
Arguments SRange {V Rust} t lo hi inclusive.
Arguments SAnd {V Rust} p q.
Arguments SOr {V Rust} p q.

Inductive sarg (V Rust : Type) : Type :=
| SAName (x : string)
| SAWild
| SALit (v : V)
| SAExpr (e : Rust).
Arguments SAName {V Rust} x.
Arguments SAWild {V Rust}.
Arguments SALit {V Rust} v.
Arguments SAExpr {V Rust} e.

Inductive shead_arg (Rust : Type) : Type :=
| SHName (x : string)
| SHExpr (e : Rust).
Arguments SHName {Rust} x.
Arguments SHExpr {Rust} e.

Inductive sitem (V Rust : Type) : Type :=
| SAtom (relation : string) (args : list (sarg V Rust))
| SNeg (relation : string) (args : list (sarg V Rust))
| SWhere (p : spred V Rust)
| SIf (e : Rust)
| SLet (x : option string) (e : Rust)
| SFor (x : option string) (e : Rust)
| SBlock (k : CQ.kind) (branches : list (list (sitem V Rust))).
Arguments SAtom {V Rust} relation args.
Arguments SNeg {V Rust} relation args.
Arguments SWhere {V Rust} p.
Arguments SIf {V Rust} e.
Arguments SLet {V Rust} x e.
Arguments SFor {V Rust} x e.
Arguments SBlock {V Rust} k branches.

Record squery (V Rust : Type) : Type := SQuery {
  shead_rel : string;
  shead : list (shead_arg Rust);
  sbody : list (sitem V Rust);
  scaptures : list (capture V Rust);
}.
Arguments SQuery {V Rust} shead_rel shead sbody scaptures.
Arguments shead_rel {V Rust} _.
Arguments shead {V Rust} _.
Arguments sbody {V Rust} _.
Arguments scaptures {V Rust} _.

Record sprogram (V Rust : Type) : Type := SProgram {
  sdecls : list decl;
  squery_of : squery V Rust;
}.
Arguments SProgram {V Rust} sdecls squery_of.
Arguments sdecls {V Rust} _.
Arguments squery_of {V Rust} _.

(** The input relations: every declaration except the head's (lib.rs:118-122). *)
Definition sinputs {V Rust} (p : sprogram V Rust) : list decl :=
  filter (fun d => negb (String.eqb (fst d) (shead_rel (squery_of p)))) (sdecls p).

Section SitemInd.
Context {V Rust : Type}.
Variable P : sitem V Rust -> Prop.
Hypothesis HAtom : forall R args, P (SAtom R args).
Hypothesis HNeg : forall R args, P (SNeg R args).
Hypothesis HWhere : forall p, P (SWhere p).
Hypothesis HIf : forall e, P (SIf e).
Hypothesis HLet : forall x e, P (SLet x e).
Hypothesis HFor : forall x e, P (SFor x e).
Hypothesis HBlock : forall k bs, Forall (Forall P) bs -> P (SBlock k bs).

Fixpoint sitem_ind' (i : sitem V Rust) : P i :=
  match i with
  | SAtom R args => HAtom R args
  | SNeg R args => HNeg R args
  | SWhere p => HWhere p
  | SIf e => HIf e
  | SLet x e => HLet x e
  | SFor x e => HFor x e
  | SBlock k bs =>
      HBlock k bs
        ((fix outer (bs : list (list (sitem V Rust))) : Forall (Forall P) bs :=
            match bs with
            | [] => Forall_nil _
            | b :: bs' =>
                Forall_cons b
                  ((fix inner (b : list (sitem V Rust)) : Forall P b :=
                      match b with
                      | [] => Forall_nil _
                      | i :: b' => Forall_cons i (sitem_ind' i) (inner b')
                      end) b)
                  (outer bs')
            end) bs)
  end.
End SitemInd.

(** Names an item binds (its scope contribution): bare atom names, the
    [let]/[for] identifier, and a block's interface (the names every branch
    binds), as [cq::blocks::bound] (blocks.rs:184-207). *)
Fixpoint sbinders {V Rust} (i : sitem V Rust) : list string :=
  match i with
  | SAtom _ args => flat_map (fun a => match a with SAName x => [x] | _ => [] end) args
  | SLet (Some x) _ | SFor (Some x) _ => [x]
  | SBlock _ bs => CQ.common (map (flat_map sbinders) bs)
  | _ => []
  end.

(** Written-order Kleisli composition (generic in the clause type). *)
Fixpoint kl {A V : Type} (F : A -> row V -> row V -> Prop) (b : list A) (rho r : row V) : Prop :=
  match b with
  | [] => r = rho
  | i :: b' => exists r', F i rho r' /\ kl F b' r' r
  end.

Section Surface.
Context {V Rust : Type} (H : Host V Rust) (db : database V).

Notation row := (row V).

Definition sterm_value (h rho : row) (t : sterm V Rust) : option V :=
  match t with
  | SName x => env h rho x
  | SLit v => Some v
  | SExpr e => rust_value H e (env h rho)
  end.

Fixpoint spred_den (h rho : row) (p : spred V Rust) : Prop :=
  match p with
  | SCmp l c r =>
      exists a b, sterm_value h rho l = Some a /\ sterm_value h rho r = Some b /\ cmp_den H c a b
  | SIn t ts =>
      exists a, sterm_value h rho t = Some a /\ exists u, In u ts /\ sterm_value h rho u = Some a
  | SRange t lo hi inclusive =>
      exists a l u, sterm_value h rho t = Some a /\ sterm_value h rho lo = Some l /\
               sterm_value h rho hi = Some u /\ v_leb H l a = true /\
               (if inclusive then v_leb H a u = true else v_leb H a u = true /\ a <> u)
  | SAnd p q => spred_den h rho p /\ spred_den h rho q
  | SOr p q => spred_den h rho p \/ spred_den h rho q
  end.

(** Bare names and literals of one atom, left to right: a name already bound
    (by [rho] or earlier in this atom) compares, otherwise it binds. *)
Fixpoint sbind (args : list (sarg V Rust)) (t : list V) (rho r : row) : Prop :=
  match args, t with
  | [], [] => r = rho
  | SAName x :: args', v :: t' =>
      (lookup rho x = Some v /\ sbind args' t' rho r) \/
      (lookup rho x = None /\ sbind args' t' (update rho x v) r)
  | SALit c :: args', v :: t' => c = v /\ sbind args' t' rho r
  | SAWild :: args', _ :: t' => sbind args' t' rho r
  | SAExpr _ :: args', _ :: t' => sbind args' t' rho r
  | _, _ => False
  end.

(** Computed arguments see the incoming scope plus all bare binders of this
    atom ([r], the row after [sbind]; ir_cq.tex:64-70). *)
Fixpoint scomputed (h : row) (args : list (sarg V Rust)) (t : list V) (r : row) : Prop :=
  match args, t with
  | SAExpr e :: args', v :: t' => rust_value H e (env h r) = Some v /\ scomputed h args' t' r
  | _ :: args', _ :: t' => scomputed h args' t' r
  | _, _ => True
  end.

Fixpoint sneg_den (h rho : row) (args : list (sarg V Rust)) (t : list V) : Prop :=
  match args, t with
  | [], [] => True
  | SAWild :: args', _ :: t' => sneg_den h rho args' t'
  | SAName x :: args', v :: t' => env h rho x = Some v /\ sneg_den h rho args' t'
  | SALit c :: args', v :: t' => c = v /\ sneg_den h rho args' t'
  | SAExpr e :: args', v :: t' => rust_value H e (env h rho) = Some v /\ sneg_den h rho args' t'
  | _, _ => False
  end.

Definition sbind_opt (x : option string) (rho : row) (v : V) : row :=
  match x with Some x => update rho x v | None => rho end.

Fixpoint sitem_den (h : row) (i : sitem V Rust) (rho r : row) {struct i} : Prop :=
  match i with
  | SAtom R args =>
      exists ts, assoc db R = Some ts /\ exists t, In t ts /\ sbind args t rho r /\ scomputed h args t r
  | SNeg R args =>
      exists ts, assoc db R = Some ts /\ r = rho /\ ~ (exists t, In t ts /\ sneg_den h rho args t)
  | SWhere p => r = rho /\ spred_den h rho p
  | SIf e => r = rho /\ rust_test H e (env h rho) = Some true
  | SLet x e => exists v, rust_value H e (env h rho) = Some v /\ r = sbind_opt x rho v
  | SFor x e =>
      exists vs v, rust_iter H e (env h rho) = Some vs /\ In v vs /\ r = sbind_opt x rho v
  | SBlock CQ.Union bs =>
      exists r', any_P (fun b => kl (sitem_den h) b rho r') bs /\
            r = restrict r' (dom rho ++ CQ.common (map (flat_map sbinders) bs))
  | SBlock CQ.Fallback bs =>
      exists r', first_P (fun b r' => kl (sitem_den h) b rho r') bs r' /\
            r = restrict r' (dom rho ++ CQ.common (map (flat_map sbinders) bs))
  end.

Definition sbody_den (h : row) (b : list (sitem V Rust)) (rho r : row) : Prop :=
  kl (sitem_den h) b rho r.

Definition shead_value (h rho : row) (a : shead_arg Rust) : option V :=
  match a with
  | SHName x => env h rho x
  | SHExpr e => rust_value H e (env h rho)
  end.

(** The meaning of a surface program: run the authored captures once on the
    host; if every [if] capture holds, compose the body from the unit row,
    then evaluate the head. *)
Definition sanswers_den (p : sprogram V Rust) (params : row) (t : list V) : Prop :=
  exists h, captures_eval H params (scaptures (squery_of p)) = Some (h, true) /\
    exists rho, sbody_den h (sbody (squery_of p)) [] rho /\
      mapM (shead_value h rho) (shead (squery_of p)) = Some t.

End Surface.
