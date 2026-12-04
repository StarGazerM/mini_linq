(* Filter rules as views: DL-Specialize, DL-FilterView, DL-SubtreeView.

   A body atom R(c, x) with constants (or an atom-local repeat R(x, x, y)) is
   replaced by R_P(x) where R_P is defined by the filter rule
   R_P(x) :- R(c, x).  This file proves the three facts the lowering needs:

   1. View invariant (DL-FilterView): maintaining R_P from R's admitted delta
      in the same publication gives R_P = sigma_P R in every round (no lag).
   2. Projection soundness (DL-Specialize): dropping the fixed columns is
      injective on sigma_P R, so R_P has exactly the atom's rows.
   3. Subtree (DL-SubtreeView): in a run sorted lexicographically, the rows
      with a fixed leading prefix are contiguous, and sorted by the rest. *)

From Stdlib Require Import List Arith Lia Sorting.Sorted.
Import ListNotations.

(* ------------------------------------------------------------------ *)
(* 1. View invariant: sigma commutes with admission.                   *)
(* ------------------------------------------------------------------ *)

Section View.
  Variable A : Type.
  Definition rel := A -> Prop.
  Variable P : A -> Prop.

  Definition sel (S : rel) : rel := fun x => S x /\ P x.
  Definition minus (S T : rel) : rel := fun x => S x /\ ~ T x.
  Definition union (S T : rel) : rel := fun x => S x \/ T x.

  Lemma sel_minus : forall D R x, sel (minus D R) x <-> minus (sel D) (sel R) x.
  Proof.
    unfold sel, minus; intros D R x; split.
    - intros [[HD HnR] HP]; split; [tauto | intros [HR _]; exact (HnR HR)].
    - intros [[HD HP] HnRP]; repeat split; auto.
  Qed.

  Lemma sel_union : forall S T x, sel (union S T) x <-> union (sel S) (sel T) x.
  Proof. unfold sel, union; intros; tauto. Qed.

  (* Rounds: candidates D r; admitted fresh rows F r = D r \ R r;
     R (S r) = R r + F r.  The view is maintained only from F. *)
  Variable Rs : nat -> rel.
  Variable D : nat -> rel.
  Definition fresh (r : nat) : rel := minus (D r) (Rs r).
  Hypothesis admit : forall r x, Rs (S r) x <-> union (Rs r) (fresh r) x.

  Fixpoint view (r : nat) : rel :=
    match r with
    | O => sel (Rs O)
    | S r' => union (view r') (sel (fresh r'))
    end.

  Lemma sel_step : forall r x, sel (Rs (S r)) x <-> union (sel (Rs r)) (sel (fresh r)) x.
  Proof.
    intros r x. unfold sel, union. rewrite (admit r x). unfold union. tauto.
  Qed.

  Theorem view_invariant : forall r x, view r x <-> sel (Rs r) x.
  Proof.
    induction r as [|r IH]; intros x; simpl; [tauto|].
    rewrite sel_step. unfold union. rewrite IH. tauto.
  Qed.

  (* The view's own delta is sigma of R's fresh rows, and it is exactly the
     admission of sigma of the candidates against the view: same round. *)
  Theorem view_delta : forall r x,
      sel (fresh r) x <-> minus (sel (D r)) (view r) x.
  Proof.
    intros r x. unfold fresh. rewrite sel_minus. unfold minus.
    rewrite view_invariant. tauto.
  Qed.
End View.

(* ------------------------------------------------------------------ *)
(* 2. Projection soundness.                                            *)
(* ------------------------------------------------------------------ *)

Section Projection.
  Variable K X : Type.

  (* Constants: a row is (fixed part, rest); the filter fixes the fixed part
     to c; R_P keeps only the rest.  The atom R(c, x) reads x iff R(c, x). *)
  Variable c : K.
  Definition atom_reads (R : K * X -> Prop) (x : X) : Prop := R (c, x).
  Definition R_P (R : K * X -> Prop) (x : X) : Prop :=
    exists a, (R a /\ fst a = c) /\ snd a = x.

  Theorem specialize_const : forall R x, R_P R x <-> atom_reads R x.
  Proof.
    unfold R_P, atom_reads; intros R x; split.
    - intros [[k y] [[HR Hk] Hy]]; simpl in *; subst; exact HR.
    - intros HR; exists (c, x); simpl; auto.
  Qed.

  Theorem proj_injective_const : forall a b : K * X,
      fst a = c -> fst b = c -> snd a = snd b -> a = b.
  Proof. intros [ka xa] [kb xb]; simpl; intros -> -> ->; reflexivity. Qed.

  (* Repeats: a row is (x, x', rest); the filter is x = x'; R_eq keeps
     (x, rest).  The atom R(x, x, y) reads (x, y) iff R(x, x, y). *)
  Definition atom_reads_rep (R : X * X * K -> Prop) (xy : X * K) : Prop :=
    R (fst xy, fst xy, snd xy).
  Definition R_eq (R : X * X * K -> Prop) (xy : X * K) : Prop :=
    exists a, (R a /\ fst (fst a) = snd (fst a)) /\ (fst (fst a), snd a) = xy.

  Theorem specialize_repeat : forall R xy, R_eq R xy <-> atom_reads_rep R xy.
  Proof.
    unfold R_eq, atom_reads_rep; intros R [x y]; simpl; split.
    - intros [[[x1 x2] k] [[HR Heq] Hxy]]; simpl in *.
      inversion Hxy; subst. exact HR.
    - intros HR; exists (x, x, y); simpl; auto.
  Qed.

  Theorem proj_injective_repeat : forall a b : X * X * K,
      fst (fst a) = snd (fst a) -> fst (fst b) = snd (fst b) ->
      (fst (fst a), snd a) = (fst (fst b), snd b) -> a = b.
  Proof.
    intros [[a1 a2] ak] [[b1 b2] bk]; simpl; intros Ha Hb H.
    inversion H; subst. reflexivity.
  Qed.
End Projection.

(* ------------------------------------------------------------------ *)
(* 3. Subtree: a fixed leading prefix is a contiguous, sorted segment. *)
(* ------------------------------------------------------------------ *)

Fixpoint lex_le (a b : list nat) : Prop :=
  match a, b with
  | [], _ => True
  | _ :: _, [] => False
  | x :: a', y :: b' => x < y \/ (x = y /\ lex_le a' b')
  end.

Definition prefix (p a : list nat) : Prop := exists r, a = p ++ r.

Lemma prefix_convex : forall p a b c,
    lex_le a b -> lex_le b c -> prefix p a -> prefix p c -> prefix p b.
Proof.
  induction p as [|x p IH]; intros a b c Hab Hbc [ra Ha] [rc Hc].
  - exists b; reflexivity.
  - subst a c. destruct b as [|y b']; simpl in Hab; [contradiction|].
    simpl in Hbc.
    destruct Hab as [Hlt | [Heq Hab']]; destruct Hbc as [Hlt' | [Heq' Hbc']];
      try lia.
    subst y. destruct (IH (p ++ ra) b' (p ++ rc) Hab' Hbc')
      as [r Hr]; [exists ra; reflexivity | exists rc; reflexivity |].
    exists r. simpl. rewrite Hr. reflexivity.
Qed.

Lemma sorted_forall_after : forall (R : list nat -> list nat -> Prop) l1 x l,
    StronglySorted R (l1 ++ x :: l) -> Forall (R x) l.
Proof.
  intros R l1; induction l1 as [|y l1 IH]; intros x l H; simpl in H.
  - apply StronglySorted_inv in H. tauto.
  - apply StronglySorted_inv in H. apply (IH x l). tauto.
Qed.

Lemma sorted_between : forall s l1 a l2 b l3 c l4,
    StronglySorted lex_le s ->
    s = l1 ++ a :: l2 ++ b :: l3 ++ c :: l4 ->
    lex_le a b /\ lex_le b c.
Proof.
  intros s l1 a l2 b l3 c l4 Hs ->. split.
  - pose proof (sorted_forall_after _ _ _ _ Hs) as H.
    rewrite Forall_forall in H. apply H. apply in_or_app. right. left. reflexivity.
  - assert (Heq : l1 ++ a :: l2 ++ b :: l3 ++ c :: l4
                  = (l1 ++ a :: l2) ++ b :: l3 ++ c :: l4)
      by (rewrite <- app_assoc; reflexivity).
    rewrite Heq in Hs.
    pose proof (sorted_forall_after _ _ _ _ Hs) as H.
    rewrite Forall_forall in H. apply H. apply in_or_app. right. left. reflexivity.
Qed.

(* DL-SubtreeView: any row between two rows of the subtree is in it, so the
   subtree [lo, hi) is contiguous. *)
Theorem subtree_contiguous : forall p s l1 a l2 b l3 c l4,
    StronglySorted lex_le s ->
    s = l1 ++ a :: l2 ++ b :: l3 ++ c :: l4 ->
    prefix p a -> prefix p c -> prefix p b.
Proof.
  intros p s l1 a l2 b l3 c l4 Hs Hsplit Ha Hc.
  destruct (sorted_between s l1 a l2 b l3 c l4 Hs Hsplit) as [Hab Hbc].
  exact (prefix_convex p a b c Hab Hbc Ha Hc).
Qed.

(* Inside the subtree, the order is the order of the remaining columns. *)
Theorem subtree_suffix_order : forall p u v,
    lex_le (p ++ u) (p ++ v) <-> lex_le u v.
Proof.
  induction p as [|x p IH]; intros u v; simpl; [tauto|].
  rewrite IH. split; [intros [H | [_ H]]; [lia | exact H] | intros H; right; auto].
Qed.

(* A filter on a non-leading column is not contiguous in general: the
   precondition "P leads the order" is necessary. *)
Theorem nonleading_not_contiguous :
  exists s l1 a l2 b l3 c l4,
    StronglySorted lex_le s /\ s = l1 ++ a :: l2 ++ b :: l3 ++ c :: l4 /\
    nth 1 a 0 = 7 /\ nth 1 c 0 = 7 /\ nth 1 b 0 <> 7.
Proof.
  exists [[0;7]; [1;0]; [2;7]], [], [0;7], [], [1;0], [], [2;7], [].
  repeat split; try (simpl; lia).
  repeat constructor; simpl; lia.
Qed.
