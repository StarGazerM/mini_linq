(** * The executable instances extracted to the [certify] tool *)

From Stdlib Require Import List.
From MiniLinq Require Import Premises Rows Relational RustFragment.
From MiniLinq Require CQ RA.

Definition cq_answers (p : CQ.program value payload) (db : database value) (params : row value)
  : option (list (list value)) :=
  CQ.answers concrete_host db p params.

Definition ra_answers (p : RA.plan value payload) (db : database value) (params : row value)
  : option (list (list value)) :=
  RA.answers concrete_host db p params.

Theorem cq_answers_sound p db params ts :
  cq_answers p db params = Some ts ->
  forall t, In t ts <-> CQ.answers_den concrete_host db p params t.
Proof. apply CQ.answers_sound. Qed.

Theorem ra_answers_sound p db params ts :
  ra_answers p db params = Some ts ->
  forall t, In t ts <-> RA.answers_den concrete_host db p params t.
Proof. apply RA.answers_sound. Qed.
