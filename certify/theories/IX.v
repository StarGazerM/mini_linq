(** * IX: required index demands

    Syntax mirrors [cq_lang_ix::Program] ([languages/cq-lang-ix/src/lib.rs:40-96,
    282-296]): an unchanged RA′ program and named demands
    [i = @r[C] (stream | const | range)] (ir_ix.tex:4-14).

    Meaning (ir_ix.tex:32): [⟦A, D⟧_IX = ⟦A⟧_RA]: demands add no meaning. *)

From Stdlib Require Import List String ZArith.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational.
From MiniLinq Require RA.

(** [Supply] (lib.rs:41-48). *)
Inductive supply : Type := Stream | Const | Range.

(** [IndexDefinition] (lib.rs:79-96): the index name, the RA result it reads,
    its column ordinals and its supply. *)
Record demand : Type := Demand {
  i_name : string;
  i_result : string;
  i_columns : list Z;
  i_supply : supply;
}.

Record program (V Rust : Type) : Type := Program {
  ix_plan : RA.plan V Rust;
  ix_demands : list demand;
}.
Arguments Program {V Rust} ix_plan ix_demands.
Arguments ix_plan {V Rust} _.
Arguments ix_demands {V Rust} _.

Section IX.
Context {V Rust : Type} (H : Host V Rust) (db : database V).

Definition answers_den (p : program V Rust) (params : row V) (t : list V) : Prop :=
  RA.answers_den H db (ix_plan p) params t.

End IX.
