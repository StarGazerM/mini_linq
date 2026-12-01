(** * Cost of a Yannakakis reduction step on a persistent index

    One Masks edge of a stream-rooted reduction tree:
    - root (stream / delta) rows [D], each carrying the join key [fst d];
    - target [A] (an indexed inner atom), whose rows are grouped by key;
    - the target's support subtree, abstracted as [B : Y -> bool]: [B y] holds
      when target row [y] has a match there (constant equality, existence in
      another relation, or an already reduced subtree).

    The model does not depend on the index structure: [grp x A] is the match
    group of key [x], whether it comes from a hash table, a sorted run or a trie.

    Plans compared on one invocation:
    - [prepass]: reduce [A] by the support before the stream starts, then
      expand reduced groups. This covers materialized Masks (today's
      [let semi] + store + re-index), a bitmap over [A], and an exact RPT
      transfer filter. All three read every row of [A]; only what they write
      differs, and those writes are not counted (in the prepass's favour).
    - [fused]: no reduction; each root row expands its group and probes the
      support per row (L&E / pipelined semijoin), inside the stream kernel.
    - [shared]: [fused], with each distinct root key's group read once per
      invocation (grouped roots, or a per-key memo); outputs are then written
      per root row.

    Cost = rows of [A] read; each read also costs one support probe. *)

From Stdlib Require Import List Arith Lia Bool.
Import ListNotations.

(** ** Sums *)

Fixpoint sumf {X} (f : X -> nat) (l : list X) : nat :=
  match l with [] => 0 | x :: l => f x + sumf f l end.

Lemma sumf_ext {X} (f g : X -> nat) l :
  (forall x, f x = g x) -> sumf f l = sumf g l.
Proof. intro H. induction l as [|a l IH]; simpl; [reflexivity|rewrite H, IH; reflexivity]. Qed.

Lemma sumf_add {X} (f g : X -> nat) l :
  sumf (fun x => f x + g x) l = sumf f l + sumf g l.
Proof. induction l; simpl; lia. Qed.

Lemma sumf_le {X} (f g : X -> nat) l :
  (forall x, In x l -> f x <= g x) -> sumf f l <= sumf g l.
Proof.
  induction l as [|a l IH]; simpl; intro H; auto.
  assert (f a <= g a) by (apply H; now left).
  assert (sumf f l <= sumf g l) by (apply IH; intros; apply H; now right).
  lia.
Qed.

Lemma sumf_map {X W} (f : W -> nat) (h : X -> W) l :
  sumf f (map h l) = sumf (fun x => f (h x)) l.
Proof. induction l; simpl; auto. Qed.

Lemma sumf_const {X} c (l : list X) : sumf (fun _ => c) l = length l * c.
Proof. induction l; simpl; nia. Qed.

Lemma sumf_scale {X} c (f : X -> nat) l : sumf (fun x => c * f x) l = c * sumf f l.
Proof. induction l; simpl; nia. Qed.

(** ** Key multiplicity *)

Fixpoint cnt (l : list nat) (x : nat) : nat :=
  match l with [] => 0 | y :: l => (if Nat.eqb y x then 1 else 0) + cnt l x end.

Lemma cnt_notin x l : ~ In x l -> cnt l x = 0.
Proof.
  induction l as [|a l IH]; simpl; intro H; auto.
  destruct (Nat.eqb_spec a x); [subst; tauto|]. rewrite IH by tauto. reflexivity.
Qed.

Lemma cnt_in x l : In x l -> 1 <= cnt l x.
Proof.
  induction l as [|a l IH]; simpl; intro H; [contradiction|].
  destruct (Nat.eqb_spec a x); [lia|].
  destruct H as [H|H]; [congruence|]. specialize (IH H). lia.
Qed.

Lemma cnt_le_length x l : cnt l x <= length l.
Proof. induction l as [|a l IH]; simpl; auto. destruct (Nat.eqb a x); lia. Qed.

Lemma ind_notin k (g : nat -> nat) X :
  ~ In k X -> sumf (fun x => if Nat.eqb k x then g x else 0) X = 0.
Proof.
  induction X as [|a X IH]; simpl; intro H; auto.
  destruct (Nat.eqb_spec k a); [subst; tauto|]. rewrite IH by tauto. reflexivity.
Qed.

Lemma ind_in k (g : nat -> nat) X :
  NoDup X -> In k X -> sumf (fun x => if Nat.eqb k x then g x else 0) X = g k.
Proof.
  induction 1 as [|a X Ha HX IH]; simpl; intro Hin; [contradiction|].
  destruct (Nat.eqb_spec k a).
  - subst. rewrite ind_notin by assumption. lia.
  - destruct Hin as [Hin|Hin]; [congruence|]. rewrite IH by assumption. reflexivity.
Qed.

(** A sum over a list, regrouped by distinct value with multiplicities. *)
Lemma sum_by_key (g : nat -> nat) l :
  sumf g l = sumf (fun x => cnt l x * g x) (nodup Nat.eq_dec l).
Proof.
  induction l as [|a l IH]; simpl; auto.
  assert (E : forall x, ((if Nat.eqb a x then 1 else 0) + cnt l x) * g x
                        = (if Nat.eqb a x then g x else 0) + cnt l x * g x)
    by (intro x; destruct (Nat.eqb a x); nia).
  destruct (in_dec Nat.eq_dec a l) as [Hin|Hout].
  - rewrite (sumf_ext _ _ _ E), sumf_add.
    rewrite (ind_in a g _ (NoDup_nodup _ _) (proj2 (nodup_In _ _ _) Hin)).
    rewrite IH. reflexivity.
  - simpl. rewrite Nat.eqb_refl, (cnt_notin a l Hout).
    rewrite (sumf_ext _ _ _ E), sumf_add.
    rewrite (ind_notin a g _ (fun H => Hout (proj1 (nodup_In _ _ _) H))).
    rewrite IH. lia.
Qed.

Lemma sum_nodup_le (g : nat -> nat) l : sumf g (nodup Nat.eq_dec l) <= sumf g l.
Proof.
  rewrite (sum_by_key g l). apply sumf_le. intros x Hx.
  apply nodup_In, cnt_in in Hx. nia.
Qed.

Lemma sum_le_mult (g : nat -> nat) l mu :
  (forall x, cnt l x <= mu) -> sumf g l <= mu * sumf g (nodup Nat.eq_dec l).
Proof.
  intro H. rewrite (sum_by_key g l), <- sumf_scale. apply sumf_le.
  intros x _. specialize (H x). nia.
Qed.

(** ** Groups *)

Definition grp {T} (x : nat) (A : list (nat * T)) : list (nat * T) :=
  filter (fun a => Nat.eqb (fst a) x) A.
Arguments grp {T} x A : simpl never.

Lemma grp_nil {T} x : @grp T x [] = [].
Proof. reflexivity. Qed.

Lemma length_grp_cons {T} x (a : nat * T) A :
  length (grp x (a :: A)) = (if Nat.eqb (fst a) x then 1 else 0) + length (grp x A).
Proof. unfold grp. simpl. destruct (Nat.eqb (fst a) x); reflexivity. Qed.

(** Distinct keys read disjoint groups: at most [|A|] rows in total. *)
Lemma distinct_groups_le {T} (A : list (nat * T)) X :
  NoDup X -> sumf (fun x => length (grp x A)) X <= length A.
Proof.
  intro HX. induction A as [|a A IH].
  - rewrite (sumf_ext _ (fun _ => 0)) by (intro; reflexivity).
    rewrite sumf_const. simpl. lia.
  - rewrite (sumf_ext _ _ _ (fun x => length_grp_cons x a A)), sumf_add. simpl length.
    assert (sumf (fun x => if Nat.eqb (fst a) x then 1 else 0) X <= 1).
    { destruct (in_dec Nat.eq_dec (fst a) X) as [Hin|Hout].
      - pose proof (ind_in (fst a) (fun _ => 1) X HX Hin) as E.
        cbv beta in E. rewrite E. lia.
      - pose proof (ind_notin (fst a) (fun _ => 1) X Hout) as E.
        cbv beta in E. rewrite E. lia. }
    lia.
Qed.

Lemma filter_swap {T} (p q : T -> bool) l : filter p (filter q l) = filter q (filter p l).
Proof.
  induction l as [|a l IH]; simpl; auto.
  destruct (q a) eqn:Q, (p a) eqn:P; simpl; rewrite ?Q, ?P, IH; reflexivity.
Qed.

(** ** Plans *)

Section Plans.
  Context {Y Z : Type} (B : Y -> bool).

  Definition reduced (A : list (nat * Y)) := filter (fun a => B (snd a)) A.

  (** The rule's answer: each root row with each supported target row. *)
  Definition answer (D : list (nat * Z)) (A : list (nat * Y)) :=
    flat_map (fun d => map (pair d) (filter (fun a => B (snd a)) (grp (fst d) A))) D.

  (** Prepass answer: expand groups of the reduced target. *)
  Definition answer_prepass (D : list (nat * Z)) (A : list (nat * Y)) :=
    flat_map (fun d => map (pair d) (grp (fst d) (reduced A))) D.

  Theorem prepass_same_answer D A : answer_prepass D A = answer D A.
  Proof.
    unfold answer_prepass, answer, reduced, grp.
    induction D as [|d D IH]; simpl; auto.
    rewrite IH, filter_swap. reflexivity.
  Qed.

  (** Output size: rows the expansion must produce in every plan. *)
  Definition out (D : list (nat * Z)) (A : list (nat * Y)) :=
    sumf (fun d => length (grp (fst d) (reduced A))) D.

  Definition cost_prepass (D : list (nat * Z)) (A : list (nat * Y)) :=
    length A + out D A.

  Definition cost_fused (D : list (nat * Z)) (A : list (nat * Y)) :=
    sumf (fun d => length (grp (fst d) A)) D.

  Definition reads_shared (D : list (nat * Z)) (A : list (nat * Y)) :=
    sumf (fun x => length (grp x A)) (nodup Nat.eq_dec (map fst D)).

  Definition cost_shared (D : list (nat * Z)) (A : list (nat * Y)) :=
    reads_shared D A + out D A.

  Lemma fused_by_key D A :
    cost_fused D A = sumf (fun x => length (grp x A)) (map fst D).
  Proof. unfold cost_fused. rewrite sumf_map. reflexivity. Qed.

  (** Sharing by key never reads more than the prepass ... *)
  Theorem shared_le_prepass D A : cost_shared D A <= cost_prepass D A.
  Proof.
    unfold cost_shared, cost_prepass, reads_shared.
    pose proof (distinct_groups_le A _ (NoDup_nodup Nat.eq_dec (map fst D))). lia.
  Qed.

  (** ... and its group reads never exceed the per-row fused plan's. *)
  Theorem shared_reads_le_fused D A : reads_shared D A <= cost_fused D A.
  Proof. unfold reads_shared. rewrite fused_by_key. apply sum_nodup_le. Qed.

  (** Per-row fused costs at most the root-key multiplicity [mu] times the
      prepass, without any sharing. *)
  Theorem fused_le_mult D A mu :
    (forall x, cnt (map fst D) x <= mu) -> cost_fused D A <= mu * cost_prepass D A.
  Proof.
    intro H. rewrite fused_by_key.
    pose proof (sum_le_mult (fun x => length (grp x A)) (map fst D) mu H).
    pose proof (distinct_groups_le A _ (NoDup_nodup Nat.eq_dec (map fst D))).
    unfold cost_prepass. nia.
  Qed.

  (** Unique root keys (mu = 1): per-row fused never reads more than the prepass. *)
  Corollary fused_le_prepass_unique D A :
    (forall x, cnt (map fst D) x <= 1) -> cost_fused D A <= cost_prepass D A.
  Proof. intro H. pose proof (fused_le_mult D A 1 H). lia. Qed.
End Plans.

(** ** Both one-sided plans are unboundedly bad on some instance *)

Lemma length_repeat' {T} (t : T) n : length (repeat t n) = n.
Proof. induction n; simpl; auto. Qed.

Lemma length_seq' s n : length (seq s n) = n.
Proof. revert s. induction n; simpl; auto. Qed.

Lemma grp_repeat_other {T} x y (t : T) n : x <> y -> grp x (repeat (y, t) n) = [].
Proof.
  intro H. unfold grp. induction n as [|n IH]; simpl; auto.
  destruct (Nat.eqb_spec y x); [congruence|]. exact IH.
Qed.

Lemma grp_repeat_same {T} x (t : T) n : grp x (repeat (x, t) n) = repeat (x, t) n.
Proof. unfold grp. induction n as [|n IH]; simpl; auto. rewrite Nat.eqb_refl, IH. reflexivity. Qed.

Lemma reduced_true {Y} (A : list (nat * Y)) : reduced (fun _ => true) A = A.
Proof. unfold reduced. induction A; simpl; congruence. Qed.

Lemma reduced_false {Y} (A : list (nat * Y)) : reduced (fun _ => false) A = [].
Proof. unfold reduced. induction A; simpl; auto. Qed.

(** Semi-naive shape: one delta row, a large inner relation, every row
    supported.  Fused and shared read 1 row; every prepass reads n + 1. *)
Definition D1 : list (nat * nat) := [(0, 0)].
Definition A1 n : list (nat * nat) := (0, 0) :: repeat (1, 0) n.
Arguments A1 n : simpl never.

Lemma A1_group n : length (grp 0 (A1 n)) = 1.
Proof. unfold A1. rewrite length_grp_cons, grp_repeat_other by lia. reflexivity. Qed.

Theorem prepass_unbounded n :
  cost_fused D1 (A1 n) = 1 /\
  cost_shared (fun _ : nat => true) D1 (A1 n) = 2 /\
  cost_prepass (fun _ : nat => true) D1 (A1 n) = n + 2.
Proof.
  assert (O : out (fun _ : nat => true) D1 (A1 n) = 1).
  { unfold out. rewrite reduced_true. simpl.
    rewrite ?A1_group, ?grp_repeat_other by lia. simpl. lia. }
  split; [|split].
  - unfold cost_fused. simpl. rewrite ?A1_group, ?grp_repeat_other by lia. simpl. lia.
  - unfold cost_shared, reads_shared. rewrite O. simpl.
    rewrite ?A1_group, ?grp_repeat_other by lia. simpl. lia.
  - unfold cost_prepass. rewrite O. unfold A1. simpl. rewrite length_repeat'. lia.
Qed.

(** Dangling shape: n root rows share one key whose n target rows all lack
    support (no answer).  Per-row fused reads n*n; the prepass and shared
    read n.  The factor is the key multiplicity, so [fused_le_mult] is tight. *)
Definition D2 n : list (nat * nat) := map (fun z => (0, z)) (seq 0 n).
Definition A2 n : list (nat * nat) := repeat (0, 0) n.

Theorem fused_unbounded n :
  cost_fused (D2 n) (A2 n) = n * n /\
  out (fun _ : nat => false) (D2 n) (A2 n) = 0 /\
  cost_prepass (fun _ : nat => false) (D2 n) (A2 n) = n /\
  cost_shared (fun _ : nat => false) (D2 n) (A2 n) <= n /\
  (forall x, cnt (map fst (D2 n)) x <= n).
Proof.
  assert (O : out (fun _ : nat => false) (D2 n) (A2 n) = 0).
  { unfold out. rewrite reduced_false.
    rewrite (sumf_ext _ (fun _ => 0)) by (intro; rewrite grp_nil; reflexivity).
    rewrite sumf_const. lia. }
  assert (P : cost_prepass (fun _ : nat => false) (D2 n) (A2 n) = n).
  { unfold cost_prepass. rewrite O. unfold A2. rewrite length_repeat'. lia. }
  split; [|split; [|split; [|split]]].
  - unfold cost_fused, D2. rewrite sumf_map.
    rewrite (sumf_ext _ (fun _ => n))
      by (intro; simpl; unfold A2; rewrite grp_repeat_same, length_repeat'; reflexivity).
    rewrite sumf_const, length_seq'. reflexivity.
  - exact O.
  - exact P.
  - pose proof (shared_le_prepass (fun _ : nat => false) (D2 n) (A2 n)). lia.
  - intro x. pose proof (cnt_le_length x (map fst (D2 n))).
    unfold D2 in *. rewrite !length_map, length_seq' in H. exact H.
Qed.
