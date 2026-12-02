(** * Host premises as explicit parameters

    The formal paper fixes five host premises in [doc/formal/denotation.tex]
    lines 93-112.  None of them is a global [Axiom] here: the first two are
    fields of the [Host] record (every definition and theorem in [CQ.v] and
    [RA.v] is generalised over a [Host] value), the last three are stated as
    predicates ([Definition]s) that a concrete host may or may not satisfy.

    - [v_eqb], [v_eqb_spec]: "Leibniz admissibility. Representation equality
      decides value identity for every column compared, joined, keyed, grouped
      or deduplicated." (denotation.tex:96-98).  The relational denotations
      use Leibniz [=]; the interpreters use [v_eqb]; [v_eqb_spec] is exactly
      what links them.
    - [v_leb] and its laws: "Order. Representation order terminates and is a
      total order consistent with identity." (denotation.tex:99-100, and
      ORD-Admissible, ir_cq.tex:137-138).  Termination is automatic for a
      Rocq function; "consistent with identity" is antisymmetry.
    - [rust_value], [rust_test], [rust_iter]: the opaque Rust expressions of
      [let], [if] and [for] (and closed host operands), as functions of the
      lexical environment.  Their premises are
      [TotalValue]/[TotalTest] ("Total functional Rust", denotation.tex:101-104),
      [TotalIter] ("Finite pure generators", denotation.tex:105-107; finiteness
      is structural: an iterator denotes a [list]) and
      [FreeVariablePreservation] ("Free-variable preservation",
      denotation.tex:108-111).  Purity is structural: a Rocq function has no
      effects.
    - [v_count], [v_sum], [v_option]: the values of the four group folds
      (count, sum, min, max; languages/cq-lang-cq/src/lib.rs:13-19,
      cq-syntax/src/algebra.rs:31-73).  [count()] is the number of distinct
      valuations of a group ([usize]); [sum(x)] folds the argument values with
      the column type's [+] from its [Default] ([v_sum], [None] on a value
      outside the type: a premise violation); [min]/[max] are [Option<T>]
      ([v_option]) of the least/greatest argument in representation order.
      [v_sum_perm]: the sum does not depend on the order of the valuations
      (the fold order is not meaning: the realisation folds an unordered
      set, passes/cq-physical-realization/src/operators.rs:6-7).

    Evaluation returns [option]: [None] is "outside the premise" (a panic, an
    ill-typed value or an unbound name).  The written denotation has no bottom
    (T X = Set_fin X, denotation.tex:37); an interpreter that meets [None]
    reports a premise violation instead of an answer. *)

From Stdlib Require Import List String Bool Permutation.
Import ListNotations.

Record Host (V Rust : Type) : Type := {
  v_eqb : V -> V -> bool;
  v_eqb_spec : forall a b, v_eqb a b = true <-> a = b;
  v_leb : V -> V -> bool;
  v_leb_refl : forall a, v_leb a a = true;
  v_leb_trans : forall a b c, v_leb a b = true -> v_leb b c = true -> v_leb a c = true;
  v_leb_antisym : forall a b, v_leb a b = true -> v_leb b a = true -> a = b;
  v_leb_total : forall a b, v_leb a b = true \/ v_leb b a = true;
  rust_value : Rust -> (string -> option V) -> option V;
  rust_test : Rust -> (string -> option V) -> option bool;
  rust_iter : Rust -> (string -> option V) -> option (list V);
  rust_fv : Rust -> list string;
  v_count : nat -> V;
  v_sum : list V -> option V;
  v_sum_perm : forall l1 l2, Permutation l1 l2 -> v_sum l1 = v_sum l2;
  v_option : option V -> V;
}.

Arguments v_eqb {V Rust} h _ _.
Arguments v_eqb_spec {V Rust} h _ _.
Arguments v_leb {V Rust} h _ _.
Arguments v_leb_refl {V Rust} h _.
Arguments v_leb_trans {V Rust} h _ _ _ _ _.
Arguments v_leb_antisym {V Rust} h _ _ _ _.
Arguments v_leb_total {V Rust} h _ _.
Arguments rust_value {V Rust} h _ _.
Arguments rust_test {V Rust} h _ _.
Arguments rust_iter {V Rust} h _ _.
Arguments rust_fv {V Rust} h _.
Arguments v_count {V Rust} h _.
Arguments v_sum {V Rust} h _.
Arguments v_sum_perm {V Rust} h _ _ _.
Arguments v_option {V Rust} h _.

Section Premises.
Context {V Rust : Type} (H : Host V Rust).

Definition agree_on (xs : list string) (s1 s2 : string -> option V) : Prop :=
  forall x, In x xs -> s1 x = s2 x.

Definition defined_on (xs : list string) (s : string -> option V) : Prop :=
  forall x, In x xs -> s x <> None.

(** Free-variable preservation (denotation.tex:108-111): evaluation depends
    only on the payload's conservative free variables. *)
Definition FreeVariablePreservation : Prop :=
  forall e s1 s2, agree_on (rust_fv H e) s1 s2 ->
    rust_value H e s1 = rust_value H e s2 /\
    rust_test H e s1 = rust_test H e s2 /\
    rust_iter H e s1 = rust_iter H e s2.

(** Total functional Rust (denotation.tex:101-104), per payload: once its
    free variables are bound, evaluation succeeds. *)
Definition TotalValue (e : Rust) : Prop :=
  forall s, defined_on (rust_fv H e) s -> rust_value H e s <> None.
Definition TotalTest (e : Rust) : Prop :=
  forall s, defined_on (rust_fv H e) s -> rust_test H e s <> None.
(** Finite pure generators (denotation.tex:105-107). *)
Definition TotalIter (e : Rust) : Prop :=
  forall s, defined_on (rust_fv H e) s -> rust_iter H e s <> None.

Lemma v_eqb_refl : forall a, v_eqb H a a = true.
Proof. intro a. apply (v_eqb_spec H). reflexivity. Qed.

Lemma v_eqb_false : forall a b, v_eqb H a b = false <-> a <> b.
Proof.
  intros a b. split.
  - intros E Hab. apply (v_eqb_spec H) in Hab. congruence.
  - intros Hab. destruct (v_eqb H a b) eqn:E; auto.
    apply (v_eqb_spec H) in E. contradiction.
Qed.

End Premises.
