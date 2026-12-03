(** * The extracted validator for the concrete host

    [ra_validate q p] is [Validate.validate_reason] for the host of
    [RustFragment.v], with syntactic equality of Rust payloads.
    [ra_validate_sound]: when it returns [None] (accepted), the RA′ plan and
    the CQ_NF program have the same answers on every database whose tuples
    have the declared widths and for every parameter row. *)

From Stdlib Require Import List String Bool ZArith.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational RustFragment Validate.
From MiniLinq Require CQ RA.

Definition arith_eqb (a b : arith) : bool :=
  match a, b with
  | Add, Add | Sub, Sub | Mul, Mul | Div, Div | Rem, Rem => true
  | _, _ => false
  end.

Fixpoint rexpr_eqb (a b : rexpr) : bool :=
  match a, b with
  | RVar x, RVar y => String.eqb x y
  | RInt z, RInt w => Z.eqb z w
  | RBool x, RBool y => Bool.eqb x y
  | RStr x, RStr y | RChar x, RChar y => String.eqb x y
  | RNeg e, RNeg f => rexpr_eqb e f
  | RNot e, RNot f => rexpr_eqb e f
  | RArith o l r, RArith o' l' r' => arith_eqb o o' && rexpr_eqb l l' && rexpr_eqb r r'
  | RCmp c l r, RCmp c' l' r' => cmp_eqb c c' && rexpr_eqb l l' && rexpr_eqb r r'
  | RAnd l r, RAnd l' r' => rexpr_eqb l l' && rexpr_eqb r r'
  | ROr l r, ROr l' r' => rexpr_eqb l l' && rexpr_eqb r r'
  | RLet x e b, RLet y f c => String.eqb x y && rexpr_eqb e f && rexpr_eqb b c
  | _, _ => false
  end.

Lemma rexpr_eqb_sound a : forall b, rexpr_eqb a b = true -> a = b.
Proof.
  induction a; intros [] E; simpl in E; try discriminate; rewrite ?andb_true_iff in E;
    repeat match goal with
           | E : _ /\ _ |- _ => destruct E
           | E : String.eqb _ _ = true |- _ => apply String.eqb_eq in E
           | E : Z.eqb _ _ = true |- _ => apply Z.eqb_eq in E
           | E : Bool.eqb _ _ = true |- _ => apply Bool.eqb_prop in E
           | E : cmp_eqb _ _ = true |- _ => apply cmp_eqb_sound in E
           | E : arith_eqb ?o ?o' = true |- _ => destruct o, o'; try discriminate; clear E
           end; subst; f_equal; auto.
Qed.

Fixpoint rgen_eqb (a b : rgen) : bool :=
  match a, b with
  | GRange lo hi i, GRange lo' hi' i' => rexpr_eqb lo lo' && rexpr_eqb hi hi' && Bool.eqb i i'
  | GVec es, GVec es' => list_eqb rexpr_eqb es es'
  | GLet x e g, GLet y f g' => String.eqb x y && rexpr_eqb e f && rgen_eqb g g'
  | GMap x g b, GMap y g' c => opt_eqb String.eqb x y && rgen_eqb g g' && rexpr_eqb b c
  | _, _ => false
  end.

Lemma rgen_eqb_sound a : forall b, rgen_eqb a b = true -> a = b.
Proof.
  induction a; intros [] E; simpl in E; try discriminate; rewrite ?andb_true_iff in E;
    repeat match goal with
           | E : _ /\ _ |- _ => destruct E
           | E : String.eqb _ _ = true |- _ => apply String.eqb_eq in E
           | E : Bool.eqb _ _ = true |- _ => apply Bool.eqb_prop in E
           | E : rexpr_eqb _ _ = true |- _ => apply rexpr_eqb_sound in E
           | E : list_eqb rexpr_eqb _ _ = true |- _ => apply (list_eqb_sound _ rexpr_eqb_sound) in E
           | E : opt_eqb String.eqb _ _ = true |- _ => apply (opt_eqb_sound _ str_eqb_sound) in E
           end; subst; f_equal; auto.
Qed.

Fixpoint payload_eqb (a b : payload) : bool :=
  match a, b with
  | PScalar e, PScalar f => rexpr_eqb e f
  | PIter g, PIter g' => rgen_eqb g g'
  | PDomain k d f t, PDomain k' d' f' t' =>
      String.eqb k k' && String.eqb d d' && dfun_eqb f f' && payload_eqb t t'
  | _, _ => false
  end.

Lemma payload_eqb_sound a : forall b, payload_eqb a b = true -> a = b.
Proof.
  induction a as [e|g|k d f t IH]; intros [e'|g'|k' d' f' t'] E; simpl in E; try discriminate.
  - f_equal. apply rexpr_eqb_sound; auto.
  - f_equal. apply rgen_eqb_sound; auto.
  - rewrite !andb_true_iff in E. destruct E as [[[Ek Ed] Ef] Et].
    apply String.eqb_eq in Ek, Ed. apply dfun_eqb_eq in Ef. subst. f_equal. apply IH. exact Et.
Qed.

(** [None]: accepted; [Some reason]: rejected. *)
Definition ra_validate (q : CQ.program value payload) (p : RA.plan value payload) : option string :=
  validate_reason concrete_host payload_eqb q p.

Theorem ra_validate_sound q p :
  ra_validate q p = None ->
  forall db, db_wf (CQ.decls q) db = true ->
  forall params t, RA.answers_den concrete_host db p params t <-> CQ.answers_den concrete_host db q params t.
Proof.
  intros E. apply (validate_sound concrete_host payload_eqb payload_eqb_sound
                     concrete_free_variable_preservation).
  unfold validate. unfold ra_validate in E. rewrite E. reflexivity.
Qed.

(** Diagnostics only (not used by [ra_validate]): the normalised, folded,
    head-projected normal forms of W(q) and of p. *)
Definition debug_nfs (q : CQ.program value payload) (p : RA.plan value payload)
  : option (list (NF.disj value payload) * list (NF.disj value payload)) :=
  match Written.written q with
  | Some w =>
      match Symbolic.sym_plan concrete_host w, Symbolic.sym_plan concrete_host p with
      | Some N1, Some N2 =>
          let hd := CQ.head (CQ.query_of q) in
          let eqv := fun (c : bool) => if c then nf_equiv concrete_host payload_eqb 7 1
                                       else nf_equiv concrete_host payload_eqb 7 2 in
          let prep := fun D => core concrete_host payload_eqb eqv (norm (Symbolic.proj_disj hd D)) in
          Some (map prep N1, map prep N2)
      | _, _ => None
      end
  | None => None
  end.
