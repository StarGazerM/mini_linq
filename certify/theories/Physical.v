(** * Physical: syntax and meaning by erasure to RA′

    Syntax mirrors [cq_lang_physical::Program] / [Body] / [Definition] /
    [Operator] ([languages/cq-lang-physical/src/lib.rs:72-352]) on the
    certified fragment:

    | Rocq                             | Rust                                              |
    |----------------------------------|---------------------------------------------------|
    | [mode]                           | [Mode]: [pipe], [let], [exists] (lib.rs:252-259)  |
    | [d_canon]                        | [Definition::canon] ([canon])                     |
    | [PUnit], [PRename]               | [Unit], [Rename] (shared [cq_syntax::algebra])    |
    | [PSelect Scan/Point/Range]       | [Select], [Point] ([point select]), [Range] ([range select]) |
    | [PGuard], [PBind], [PProject]    | [Guard], [Bind], [Project] (shared)               |
    | [PProbe c K l r]                 | [Probe] [probe [first/smallest] [K] l, r]        |
    | [PMerge c K l r]                 | [Merge] [merge [K] l, r]                          |
    | [PSemi c K l r]                  | [Semi] [semi [eager/lazy] [K] l, r]               |
    | [PAnti c F l r]                  | [Anti] [anti [eager/lazy] [F] l, r]               |
    | [PUnion w fused rs origin]       | [Union] [union [any/all] [fused] r1, .. [BlockOrigin]] (lib.rs:296-305) |
    | [PGroup r keys aggs]             | [Group] (shared [cq_syntax::algebra::Group], lib.rs:289) |
    | [ph_consumer_canonical]          | [consumer canonical;] (CTX-Consumer)              |
    | [ph_return_canon], [ph_return_dedup] | [return [canon] [dedup] r as Head]            |

    Meaning (ir_physical.tex:335-341, "Meaning"): erasure to RA prime.
    Probe and merge are natural joins, semi is a semijoin, point and range
    are selections; modes and canon flags are dropped; union and anti keep
    their origins (anti keeps its explicit columns [F]); [group] is RA′
    [Group] (the Rust erasure maps it to itself, lib.rs:431; the tex grammar
    of ir_physical.tex:8-13 omits [group], though :25, :196, :220 use it).  The return-boundary
    [canon]/[dedup] obligation (PH-HeadDedup, ir_physical.tex:130-132) is a
    duplicate-elimination obligation, and answers are sets
    (denotation.tex:37), so it adds no meaning.  This is exactly
    [cq_physical_lowering::erase] (passes/cq-physical-lowering/src/lib.rs:396-458),
    which the lowering's correspondence check compares with its IX input
    (correspondence.rs:12-27).

    The join keys [K] of probe/merge/semi and the execution choices are not
    part of the meaning: PH-H-Keys (ir_physical.tex:59-65) requires
    [set K = h(l) ∩ h(r)] for probe/merge/semi, which the Rust contract
    ([cq_lang_physical::contract::check]) checks; the erasure meaning does
    not depend on it (certify/README.md, "Physical", findings). *)

From Stdlib Require Import List String Bool.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational Group.
From MiniLinq Require RA.

Inductive mode : Type := Pipe | Let | Exists.

(** Per-operator execution choice ([Choice], lib.rs:356-365). *)
Inductive choice : Type := First | Smallest | Eager | Lazy.

(** How a selection reads its input: a scan, a point read (IX [const]
    supply) or a range read (IX [range] supply). *)
Inductive read : Type := Scan | Point | Range.

(** A union's witness execution ([Witness], lib.rs:307-312): [any] stops at
    the first witness, [all] enumerates every arm. *)
Inductive witness : Type := Any | All.

Inductive operator (V Rust : Type) : Type :=
| PUnit
| PRename (relation : string) (mapping : list (string * string))
          (constants : list (string * term V Rust))
| PSelect (how : read) (input : string) (equalities : list (equality V))
          (constraints : list (constraint V Rust))
| PGuard (input : string) (e : Rust) (scope : option (list string))
| PBind (input : string) (generator : bool) (x : string) (e : Rust) (scope : option (list string))
| PProject (input : string) (keep : list string)
| PProbe (c : option choice) (key : list string) (l r : string)
| PMerge (c : option choice) (key : list string) (l r : string)
| PSemi (c : option choice) (key : list string) (l r : string)
| PAnti (c : option choice) (columns : list string) (l r : string)
| PUnion (w : option witness) (fused : bool) (operands : list string) (origin : option RA.origin)
| PGroup (input : string) (keys : list string) (aggs : list aggregate).
Arguments PUnit {V Rust}.
Arguments PRename {V Rust} relation mapping constants.
Arguments PSelect {V Rust} how input equalities constraints.
Arguments PGuard {V Rust} input e scope.
Arguments PBind {V Rust} input generator x e scope.
Arguments PProject {V Rust} input keep.
Arguments PProbe {V Rust} c key l r.
Arguments PMerge {V Rust} c key l r.
Arguments PSemi {V Rust} c key l r.
Arguments PAnti {V Rust} c columns l r.
Arguments PUnion {V Rust} w fused operands origin.
Arguments PGroup {V Rust} input keys aggs.

Record definition (V Rust : Type) : Type := Definition_ {
  d_name : string;
  d_mode : mode;
  d_canon : bool;
  d_op : operator V Rust;
}.
Arguments Definition_ {V Rust} d_name d_mode d_canon d_op.
Arguments d_name {V Rust} _.
Arguments d_mode {V Rust} _.
Arguments d_canon {V Rust} _.
Arguments d_op {V Rust} _.

Record program (V Rust : Type) : Type := Program {
  ph_decls : list decl;
  ph_captures : list (capture V Rust);
  ph_consumer_canonical : bool;
  ph_defs : list (definition V Rust);
  ph_return_canon : bool;
  ph_return_dedup : bool;
  ph_output : string;
  ph_head : list string;
}.
Arguments Program {V Rust} ph_decls ph_captures ph_consumer_canonical ph_defs ph_return_canon
  ph_return_dedup ph_output ph_head.
Arguments ph_decls {V Rust} _.
Arguments ph_captures {V Rust} _.
Arguments ph_consumer_canonical {V Rust} _.
Arguments ph_defs {V Rust} _.
Arguments ph_return_canon {V Rust} _.
Arguments ph_return_dedup {V Rust} _.
Arguments ph_output {V Rust} _.
Arguments ph_head {V Rust} _.

Section Physical.
Context {V Rust : Type}.

(** Erasure (ir_physical.tex:335-341; [cq_physical_lowering::erase]). *)
Definition erase_op (op : operator V Rust) : RA.operator V Rust :=
  match op with
  | PUnit => RA.Unit
  | PRename R m C => RA.Rename R m C
  | PSelect _ r eqs cs => RA.Select r eqs cs
  | PGuard r e s => RA.Guard r e s
  | PBind r g x e s => RA.Bind r g x e s
  | PProject r keep => RA.Project r keep
  | PProbe _ _ l r | PMerge _ _ l r => RA.NaturalJoin l r
  | PSemi _ _ l r => RA.Semijoin l r
  | PAnti _ cols l r => RA.Anti cols l r
  | PUnion _ _ rs o => RA.Union rs o
  | PGroup r keys aggs => RA.Group r keys aggs
  end.

Definition erase (p : program V Rust) : RA.plan V Rust :=
  RA.Plan (ph_decls p) (ph_captures p)
          (map (fun d => (d_name d, erase_op (d_op d))) (ph_defs p))
          (ph_output p) (ph_head p).

Context (H : Host V Rust) (db : database V).

(** The meaning of a Physical program: the meaning of its erasure. *)
Definition answers_den (p : program V Rust) (params : row V) (t : list V) : Prop :=
  RA.answers_den H db (erase p) params t.

(** The interpreter: the RA′ interpreter on the erasure. *)
Definition answers (p : program V Rust) (params : row V) : option (list (list V)) :=
  RA.answers H db (erase p) params.

Theorem answers_sound p params ts :
  answers p params = Some ts -> forall t, In t ts <-> answers_den p params t.
Proof. apply RA.answers_sound. Qed.

End Physical.
