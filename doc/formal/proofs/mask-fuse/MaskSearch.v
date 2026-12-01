(** * Reductions vs fused probes with lookup search cost

    Extends [MaskCost.v]. There a group lookup has unit cost in both plans.
    In the generated code it does not:
    - the prepass's join phase probes a small published index
      ([publication_range]: dense O(1) or sparse O(log));
    - the fused plan probes the base layout ([encode_prefix] + one interval
      search per run, each a block-collective pass).

    Per-invocation costs, with nonnegative unit parameters:
    - [s]  scan one target row (locate_key + decode) in the reduction pass;
    - [p]  probe the support for one target row (both plans);
    - [b]  publish one reduced row (sort + directory), per row;
    - [c1] one root-row lookup into the published reduced index;
    - [c2] one root-row lookup into the base layout (R runs x search);
    - [e]  read one expanded target row in the join phase.

      prepass = |A|(s + p) + b|A'| + |D| c1 + OUT e
      fused   = |D| c2 + F (e + p),  F = sum over root rows of group sizes *)

From Stdlib Require Import List Arith Lia.
From MF Require Import MaskCost.
Import ListNotations.

Section Search.
  Context {Y Z : Type} (B : Y -> bool) (s p b c1 c2 e : nat).

  Definition prepass_cost (D : list (nat * Z)) (A : list (nat * Y)) :=
    length A * (s + p) + b * length (reduced B A) + length D * c1 + out B D A * e.

  Definition fused_cost (D : list (nat * Z)) (A : list (nat * Y)) :=
    length D * c2 + cost_fused D A * (e + p).

  (** Fused reads are bounded by mu times the target. *)
  Lemma fused_reads_le (D : list (nat * Z)) (A : list (nat * Y)) mu :
    (forall x, cnt (map fst D) x <= mu) -> cost_fused D A <= mu * length A.
  Proof.
    intro H. rewrite fused_by_key.
    pose proof (sum_le_mult (fun x => length (grp x A)) (map fst D) mu H).
    pose proof (distinct_groups_le A _ (NoDup_nodup Nat.eq_dec (map fst D))).
    nia.
  Qed.

  (** Sufficient condition, all terms measurable per invocation: with unique
      root keys and an expanded-row read no dearer than a scanned row, the
      fused plan is no dearer whenever the extra search cost of the delta's
      lookups is covered by what the prepass spends scanning the target. *)
  Theorem fused_le_prepass_search (D : list (nat * Z)) (A : list (nat * Y)) :
    (forall x, cnt (map fst D) x <= 1) ->
    e <= s ->
    length D * c2 <= length A * (s - e) + length D * c1 ->
    fused_cost D A <= prepass_cost D A.
  Proof.
    intros Hmu Hes Hd. unfold fused_cost, prepass_cost.
    pose proof (fused_reads_le D A 1 Hmu). nia.
  Qed.

  (** General mu: the same with the target scan credit divided by mu. *)
  Theorem fused_le_prepass_search_mu (D : list (nat * Z)) (A : list (nat * Y)) mu :
    (forall x, cnt (map fst D) x <= mu) ->
    length D * c2 + mu * length A * (e + p)
      <= length A * (s + p) + length D * c1 ->
    fused_cost D A <= prepass_cost D A.
  Proof.
    intros Hmu Hd. unfold fused_cost, prepass_cost.
    pose proof (fused_reads_le D A mu Hmu). nia.
  Qed.
End Search.

(** Neither plan dominates once search cost counts.  Seed-sized delta: every
    target row has its own root row and the base search is dear; the
    prepass is cheaper (s = p = e = 1, b = c1 = 0, c2 = 10). *)
Definition D3 : list (nat * nat) := [(0, 0); (1, 0); (2, 0)].
Definition A3 : list (nat * nat) := [(0, 0); (1, 0); (2, 0)].

Example seed_prefers_prepass :
  prepass_cost (fun _ : nat => true) 1 1 0 0 1 D3 A3 = 9 /\
  fused_cost 1 10 1 D3 A3 = 36.
Proof. split; vm_compute; reflexivity. Qed.

(** Small delta against the same search cost: one root row, a target of
    n + 1 rows.  The fused plan is cheaper for every n >= 10. *)
Theorem small_delta_prefers_fused n :
  10 <= n ->
  fused_cost 1 10 1 D1 (A1 n) < prepass_cost (fun _ : nat => true) 1 1 0 0 1 D1 (A1 n).
Proof.
  intro Hn. destruct (prepass_unbounded n) as [F [_ P]].
  unfold fused_cost, prepass_cost. rewrite F.
  unfold cost_prepass in P.
  assert (L : length (A1 n) = n + 1).
  { unfold A1. simpl. rewrite length_repeat'. lia. }
  rewrite L. simpl length. nia.
Qed.

(** ** Measured form, per invocation and summed over a fixpoint

    The mu bounds are loose when a few keys are hot (00285: max mu 1352,
    mean 1.28).  What decides is the fused plan's actual group reads F,
    which a final-relation join bounds for the whole fixpoint: each delta row
    occurs in one round, and every round's target is a subset of the final
    target. *)
Section Measured.
  Context {Y Z : Type} (B : Y -> bool) (s p b c1 c2 e : nat).

  Theorem fused_le_prepass_measured (D : list (nat * Z)) (A : list (nat * Y)) K :
    cost_fused D A <= K ->
    length D * c2 + K * (e + p) <= length A * (s + p) + length D * c1 ->
    fused_cost p c2 e D A <= prepass_cost B s p b c1 e D A.
  Proof.
    intros HF H. unfold fused_cost, prepass_cost.
    assert (cost_fused D A * (e + p) <= K * (e + p)) by (apply Nat.mul_le_mono_r; exact HF).
    lia.
  Qed.

  (** A fixpoint is a list of invocations (delta, target snapshot). *)
  Definition total {X} (f : X -> nat) (l : list X) := sumf f l.

  Theorem fixpoint_fused_le_prepass (I : list (list (nat * Z) * list (nat * Y))) K :
    total (fun i => cost_fused (fst i) (snd i)) I <= K ->
    total (fun i => length (fst i)) I * c2 + K * (e + p)
      <= total (fun i => length (snd i)) I * (s + p)
         + total (fun i => length (fst i)) I * c1 ->
    total (fun i => fused_cost p c2 e (fst i) (snd i)) I
      <= total (fun i => prepass_cost B s p b c1 e (fst i) (snd i)) I.
  Proof.
    unfold total. intros HF H.
    assert (Ef : sumf (fun i => fused_cost p c2 e (fst i) (snd i)) I
                 = sumf (fun i => length (fst i)) I * c2
                   + sumf (fun i => cost_fused (fst i) (snd i)) I * (e + p)).
    { clear HF H. induction I as [|i I IH]; simpl; [reflexivity|].
      unfold fused_cost at 1. rewrite IH. nia. }
    assert (Ep : sumf (fun i => length (snd i)) I * (s + p)
                 + sumf (fun i => length (fst i)) I * c1
                 <= sumf (fun i => prepass_cost B s p b c1 e (fst i) (snd i)) I).
    { clear HF H Ef. induction I as [|i I IH]; simpl; [lia|].
      unfold prepass_cost at 1. nia. }
    rewrite Ef.
    assert (sumf (fun i => cost_fused (fst i) (snd i)) I * (e + p) <= K * (e + p))
      by (apply Nat.mul_le_mono_r; exact HF).
    lia.
  Qed.
End Measured.
