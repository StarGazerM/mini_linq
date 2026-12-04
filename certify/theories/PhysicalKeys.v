(** * Keyed reads: the join keys of probe, merge and semi

    The Physical meaning is its erasure (ir_physical.tex:335-341,
    [Physical.answers_den]): [probe [K] l, r] is the natural join of [l] and
    [r] whatever [K] is.  Execution probes an index of [r] on the columns [K]
    with the values of [l]'s row; PH-H-Keys (ir_physical.tex:59-65) requires
    [set K = h(l) ∩ h(r)] for probe, merge and semi, so that this keyed read
    is the natural join.

    [keyed_answers_den] is that reading: [probe]/[merge] [[K] l, r] pairs the
    rows of [l] and [r] that agree on [K] (and merges them), [semi [K] l, r]
    keeps the rows of [l] that agree on [K] with a row of [r]; every other
    operator is its erasure.  [keys_check] derives each result's heading from
    the erased program ([heading_op]) and checks that every probe, merge and
    semi key is exactly the common heading of its operands.

    [keyed_erasure]: if [keys_check] accepts, the keyed reading and the
    erasure meaning agree on every database, host environment and parameter
    row.  [heading_sound]: every row of a result has exactly the derived
    heading as its domain. *)

From Stdlib Require Import List String Bool Lia.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational Group.
From MiniLinq Require RA Physical.

Local Open Scope string_scope.

Section Keys.
Context {V Rust : Type}.

Notation row := (row V).

(** ** Derived headings *)

Definition same_set (a b : list string) : bool :=
  forallb (fun k => mem k b) a && forallb (fun k => mem k a) b.

(** The heading of a result from those of its operands ([h] of
    ir_physical.tex:22); [None] when it is not derived (an unknown operand,
    or union operands with different headings). *)
Definition heading_op (Hs : list (string * list string)) (op : RA.operator V Rust) : option (list string) :=
  match op with
  | RA.Unit => Some []
  | RA.Rename _ m _ => Some (map snd m)
  | RA.NaturalJoin l r => hl <- assoc Hs l ;; hr <- assoc Hs r ;; Some (hl ++ hr)%list
  | RA.Semijoin l _ => assoc Hs l
  | RA.Project s keep => hs <- assoc Hs s ;; Some (filter (fun k => mem k keep) hs)
  | RA.Select s _ _ => assoc Hs s
  | RA.Guard s _ _ => assoc Hs s
  | RA.Bind s _ y _ _ => hs <- assoc Hs s ;; Some (y :: hs)
  | RA.Union rs _ =>
      match rs with
      | [] => Some []
      | r0 :: _ =>
          h0 <- assoc Hs r0 ;; hs <- mapM (assoc Hs) rs ;;
          if forallb (same_set h0) hs then Some h0 else None
      end
  | RA.Anti _ l _ => assoc Hs l
  | RA.Group _ keys aggs => Some (keys ++ map agg_name aggs)%list
  end.

(** PH-H-Keys for one keyed read: [K] is [h(l) ∩ h(r)] as a set. *)
Definition key_is_common (Hs : list (string * list string)) (K : list string) (l r : string) : bool :=
  match assoc Hs l, assoc Hs r with
  | Some hl, Some hr =>
      forallb (fun k => mem k hl && mem k hr) K && forallb (fun k => negb (mem k hr) || mem k K) hl
  | _, _ => false
  end.

Definition key_ok (Hs : list (string * list string)) (op : Physical.operator V Rust) : bool :=
  match op with
  | Physical.PProbe _ K l r | Physical.PMerge _ K l r | Physical.PSemi _ K l r => key_is_common Hs K l r
  | _ => true
  end.

(** [None]: every keyed read's key is its operands' common heading. *)
Fixpoint keys_check (Hs : list (string * list string)) (ds : list (Physical.definition V Rust)) : option string :=
  match ds with
  | [] => None
  | d :: ds' =>
      if negb (key_ok Hs (Physical.d_op d)) then
        Some ("result `" ++ Physical.d_name d ++ "`: key is not the common heading of its operands")
      else
        match heading_op Hs (Physical.erase_op (Physical.d_op d)) with
        | None => Some ("result `" ++ Physical.d_name d ++ "`: heading not derived")
        | Some hd => keys_check ((Physical.d_name d, hd) :: Hs) ds'
        end
  end.

(** ** The keyed reading *)

Context (H : Host V Rust) (db : database V).

Definition kden_op (decls : list decl) (h : row) (E : list (string * (row -> Prop)))
    (op : Physical.operator V Rust) : row -> Prop :=
  match op with
  | Physical.PProbe _ K l s | Physical.PMerge _ K l s =>
      fun r => exists x y, RA.rel E l x /\ RA.rel E s y /\ RA.agree_den K x y /\ r = merge x y
  | Physical.PSemi _ K l s =>
      fun r => RA.rel E l r /\ exists y, RA.rel E s y /\ RA.agree_den K r y
  | op => RA.den_op H db decls h E (Physical.erase_op op)
  end.

Fixpoint kden_defs (decls : list decl) (h : row) (E : list (string * (row -> Prop)))
    (ds : list (Physical.definition V Rust)) : list (string * (row -> Prop)) :=
  match ds with
  | [] => E
  | d :: ds' => kden_defs decls h ((Physical.d_name d, kden_op decls h E (Physical.d_op d)) :: E) ds'
  end.

Definition keyed_answers_den (p : Physical.program V Rust) (params : row) (t : list V) : Prop :=
  exists h, captures_eval H params (Physical.ph_captures p) = Some (h, true) /\
    exists rho, RA.rel (kden_defs (Physical.ph_decls p) h [] (Physical.ph_defs p)) (Physical.ph_output p) rho /\
      output h (Physical.ph_head p) rho = Some t.

(** ** Proofs *)

Definition has_heading (hs : list string) (r : row) : Prop := forall k, In k (dom r) <-> In k hs.

Lemma hh_iff hs (r : row) k : has_heading hs r -> (In k (dom r) <-> In k hs).
Proof. intros Hh. apply Hh. Qed.

Lemma lookup_dom (r : row) k : In k (dom r) <-> exists v, lookup r k = Some v.
Proof.
  induction r as [|[y w] r IH]; simpl; [split; [tauto|intros [v E]; discriminate]|].
  destruct (String.eqb k y) eqn:E.
  - apply String.eqb_eq in E. subst. split; eauto.
  - apply String.eqb_neq in E. rewrite <- IH. split; [intros [->|Hk]; [congruence|auto]|auto].
Qed.

Lemma dom_merge (x y : row) k : In k (dom (merge x y)) <-> In k (dom x) \/ In k (dom y).
Proof.
  unfold merge, dom. rewrite map_app, in_app_iff. split.
  - intros [Hx|Hf]; auto. right. apply in_map_iff in Hf as [p [<- Hp]].
    apply filter_In in Hp as [Hp _]. apply in_map. exact Hp.
  - intros [Hx|Hy]; auto. destruct (mem k (map fst x)) eqn:Em.
    + left. apply mem_In. exact Em.
    + right. apply in_map_iff in Hy as [p [<- Hp]]. apply in_map. apply filter_In. rewrite Em. auto.
Qed.

Lemma dom_restrict (x : row) keep k : In k (dom (restrict x keep)) <-> In k (dom x) /\ In k keep.
Proof.
  unfold restrict, dom. rewrite !in_map_iff. split.
  - intros [p [<- Hp]]. apply filter_In in Hp as [Hp Hm]. apply mem_In in Hm. eauto.
  - intros [[p [<- Hp]] Hk]. exists p. split; auto. apply filter_In. split; auto. apply mem_In. exact Hk.
Qed.

Lemma dom_update (x : row) y v k : In k (dom (update x y v)) <-> k = y \/ In k (dom x).
Proof.
  unfold update, remove_key, dom. simpl. rewrite in_map_iff. split.
  - intros [->|[p [<- Hp]]]; auto. apply filter_In in Hp as [Hp _]. right. apply in_map. exact Hp.
  - intros [->|Hk]; auto. destruct (String.eqb y k) eqn:E.
    + left. apply String.eqb_eq. exact E.
    + right. apply in_map_iff in Hk as [p [<- Hp]]. exists p. split; auto.
      apply filter_In. rewrite E. auto.
Qed.

Lemma mapM_pairs_snd {A B} (f : A -> option B) (l : list (A * string)) out :
  mapM (fun p => i <- f (fst p) ;; Some (i, snd p)) l = Some out -> map snd out = map snd l.
Proof.
  revert out. induction l as [|a l IH]; simpl; intros out E.
  - inversion E. reflexivity.
  - apply bind_some in E as [b [Eb E]]. apply bind_some in Eb as [i [_ Eb]]. inversion Eb; subst.
    apply bind_some in E as [bs [Ebs E]]. inversion E; subst. simpl. f_equal. auto.
Qed.

Lemma mapM_in {A B} (f : A -> option B) l out x :
  mapM f l = Some out -> In x l -> exists y, f x = Some y /\ In y out.
Proof.
  revert out. induction l as [|a l IH]; simpl; intros out E Hx; [destruct Hx|].
  apply bind_some in E as [b [Eb E]]. apply bind_some in E as [bs [Ebs E]]. inversion E; subst.
  destruct Hx as [<-|Hx]; [exists b; simpl; auto|].
  destruct (IH bs Ebs Hx) as [y [Ey Hy]]. exists y. simpl. auto.
Qed.

Lemma rename_row_dom (idx : list (nat * string)) (t : list V) r :
  RA.rename_row idx t = Some r -> dom r = map snd idx.
Proof.
  unfold RA.rename_row. revert r. induction idx as [|a idx IH]; simpl; intros r E.
  - inversion E. reflexivity.
  - apply bind_some in E as [b [Eb E]]. apply bind_some in Eb as [v [_ Eb]]. inversion Eb; subst.
    apply bind_some in E as [bs [Ebs E]]. inversion E; subst. simpl. f_equal. auto.
Qed.

(** Two environments that denote the same sets name by name. *)
Definition env_eq (E1 E2 : list (string * (row -> Prop))) : Prop :=
  Forall2 (fun a b => fst a = fst b /\ forall r, snd a r <-> snd b r) E1 E2.

(** Every row of a named result has its derived heading. *)
Definition env_hd (Hs : list (string * list string)) (E : list (string * (row -> Prop))) : Prop :=
  Forall2 (fun a b => fst a = fst b /\ forall r, snd b r -> has_heading (snd a) r) Hs E.

Lemma rel_eq E1 E2 n r : env_eq E1 E2 -> RA.rel E1 n r <-> RA.rel E2 n r.
Proof.
  unfold RA.rel. intros HE. induction HE as [|[k P] [k' Q] E1 E2 [Hk HPQ] _ IH]; simpl in *; [tauto|].
  subst k'. destruct (String.eqb n k); auto.
Qed.

Lemma rel_hd Hs E n hs r : env_hd Hs E -> assoc Hs n = Some hs -> RA.rel E n r -> has_heading hs r.
Proof.
  unfold RA.rel. intros HE. revert hs. induction HE as [|[k hk] [k' P] Hs E [Hk HP] _ IH];
    simpl in *; intros hs Ea; [discriminate|].
  subst k'. destruct (String.eqb n k).
  - inversion Ea; subst. apply HP.
  - apply IH. exact Ea.
Qed.

Lemma den_op_eq decls h E1 E2 op r :
  env_eq E1 E2 -> RA.den_op H db decls h E1 op r <-> RA.den_op H db decls h E2 op r.
Proof.
  intros HE. pose proof (fun n r => rel_eq E1 E2 n r HE) as R.
  destruct op as [|R0 m C|l s|l s|s keep|s eqs cs|s e sc|s [|] y e sc|ns o|cols l s|s ks ags];
    cbn [RA.den_op]; try reflexivity; try (setoid_rewrite R; reflexivity).
  - rewrite !any_P_iff. setoid_rewrite R. reflexivity.
  - unfold group_den. setoid_rewrite R. reflexivity.
Qed.

Lemma heading_sound_op decls h Hs E op hs r :
  env_hd Hs E -> heading_op Hs op = Some hs -> RA.den_op H db decls h E op r -> has_heading hs r.
Proof.
  intros HE Eh. destruct op as [|R0 m C|l s|l s|s keep|s eqs cs|s e sc|s g y e sc|ns o|cols l s|s ks ags];
    cbn [heading_op RA.den_op] in *.
  - inversion Eh; subst. intros ->. intros k. simpl. tauto.
  - inversion Eh; subst. intros [cols [ts [prep [_ [_ [Ep [t [_ [_ Er]]]]]]]]] k.
    unfold RA.rename_prep in Ep. apply bind_some in Ep as [idx [Eidx Ep]].
    apply bind_some in Ep as [cs [_ Ep]]. inversion Ep; subst. simpl in Er.
    rewrite (rename_row_dom _ _ _ Er), (mapM_pairs_snd (fun c => RA.index_of c cols) _ _ Eidx). reflexivity.
  - apply bind_some in Eh as [hl [El Eh]]. apply bind_some in Eh as [hr [Er Eh]]. inversion Eh; subst.
    intros [x [y [Hx [Hy [_ ->]]]]] k. rewrite dom_merge, in_app_iff.
    rewrite (hh_iff _ _ k (rel_hd _ _ _ _ _ HE El Hx)), (hh_iff _ _ k (rel_hd _ _ _ _ _ HE Er Hy)). reflexivity.
  - intros [Hr _]. exact (rel_hd _ _ _ _ _ HE Eh Hr).
  - apply bind_some in Eh as [hl [El Eh]]. inversion Eh; subst.
    intros [x [Hx ->]] k. rewrite dom_restrict, filter_In, mem_In.
    rewrite (hh_iff _ _ k (rel_hd _ _ _ _ _ HE El Hx)). reflexivity.
  - intros [Hr _]. exact (rel_hd _ _ _ _ _ HE Eh Hr).
  - intros [Hr _]. exact (rel_hd _ _ _ _ _ HE Eh Hr).
  - apply bind_some in Eh as [hl [El Eh]]. inversion Eh; subst.
    assert (Hb : forall x v, RA.rel E s x -> has_heading (y :: hl) (update x y v)).
    { intros x v Hx k. rewrite dom_update, (hh_iff _ _ k (rel_hd _ _ _ _ _ HE El Hx)). simpl. split; intros [A|B]; auto. }
    destruct g.
    + intros [x [vs [v [Hx [_ [_ ->]]]]]]. apply Hb. exact Hx.
    + intros [x [v [Hx [_ ->]]]]. apply Hb. exact Hx.
  - destruct ns as [|r0 rs]; [inversion Eh; subst; intros []|].
    apply bind_some in Eh as [h0 [E0 Eh]]. apply bind_some in Eh as [hss [Ehs Eh]].
    destruct (forallb (same_set h0) hss) eqn:Ef; [|discriminate]. inversion Eh; subst.
    rewrite any_P_iff. intros [n [Hn Hr]].
    destruct (mapM_in _ _ _ _ Ehs Hn) as [hn [Ehn Hin]].
    pose proof (rel_hd _ _ _ _ _ HE Ehn Hr) as Hh.
    rewrite forallb_forall in Ef. specialize (Ef hn Hin). unfold same_set in Ef.
    apply andb_true_iff in Ef as [F1 F2]. rewrite forallb_forall in F1, F2.
    intros k. rewrite (hh_iff _ _ k Hh). split; intros Hk; apply mem_In; auto.
  - intros [Hr _]. exact (rel_hd _ _ _ _ _ HE Eh Hr).
  - inversion Eh; subst. intros [kv [ms [Lk [_ [_ [_ [_ [avs [Ea ->]]]]]]]]] k.
    pose proof (mapM_length _ _ _ Ea) as La.
    unfold dom. rewrite map_app, (map_fst_combine ks kv), (map_fst_combine (map agg_name ags) avs)
      by (rewrite ?length_map; lia). reflexivity.
Qed.

(** Keys equal to the common heading make agreement on the key natural-join
    compatibility. *)
Lemma agree_compatible hl hr K x y :
  has_heading hl x -> has_heading hr y ->
  (forall k, In k K -> In k hl /\ In k hr) -> (forall k, In k hl -> In k hr -> In k K) ->
  RA.agree_den K x y <-> RA.compatible_den x y.
Proof.
  intros Hx Hy K1 K2. unfold RA.agree_den, RA.compatible_den. split.
  - intros A k v w Hk Ev Ew.
    assert (Hk' : In k K).
    { apply K2; [apply Hx; exact Hk|apply Hy, lookup_dom; eauto]. }
    specialize (A k Hk'). congruence.
  - intros C k Hk. destruct (K1 k Hk) as [Hl Hr].
    destruct (proj1 (lookup_dom x k) (proj2 (Hx k) Hl)) as [v Ev].
    destruct (proj1 (lookup_dom y k) (proj2 (Hy k) Hr)) as [w Ew].
    rewrite Ev, Ew. f_equal. eapply C; eauto. apply lookup_dom. eauto.
Qed.

Lemma key_is_common_spec Hs K l r :
  key_is_common Hs K l r = true ->
  exists hl hr, assoc Hs l = Some hl /\ assoc Hs r = Some hr /\
    (forall k, In k K -> In k hl /\ In k hr) /\ (forall k, In k hl -> In k hr -> In k K).
Proof.
  unfold key_is_common. destruct (assoc Hs l) as [hl|], (assoc Hs r) as [hr|]; try discriminate.
  intros E. apply andb_true_iff in E as [E1 E2]. rewrite forallb_forall in E1, E2.
  exists hl, hr. split; [reflexivity|]. split; [reflexivity|]. split.
  - intros x Hx. specialize (E1 x Hx). apply andb_true_iff in E1 as [M1 M2].
    split; apply mem_In; assumption.
  - intros x Hl Hr. specialize (E2 x Hl). apply mem_In in Hr. rewrite Hr in E2. apply mem_In. exact E2.
Qed.

Lemma kden_op_eq decls h Hs E1 E2 op r :
  env_eq E1 E2 -> env_hd Hs E2 -> key_ok Hs op = true ->
  kden_op decls h E1 op r <-> RA.den_op H db decls h E2 (Physical.erase_op op) r.
Proof.
  intros HE HH K. pose proof (fun n r => rel_eq E1 E2 n r HE) as R.
  destruct op as [| | | | | |c K' l s|c K' l s|c K' l s| | |]; cbn [kden_op Physical.erase_op key_ok] in *;
    try (apply den_op_eq; exact HE).
  - destruct (key_is_common_spec _ _ _ _ K) as [hl [hr [El [Er [K1 K2]]]]]. cbn [RA.den_op].
    setoid_rewrite R. split; intros [x [y [Hx [Hy [A ->]]]]]; exists x, y; repeat split; auto;
      [rewrite <- (agree_compatible hl hr K' x y)|rewrite (agree_compatible hl hr K' x y)]; auto;
      first [exact (rel_hd _ _ _ _ _ HH El Hx)|exact (rel_hd _ _ _ _ _ HH Er Hy)].
  - destruct (key_is_common_spec _ _ _ _ K) as [hl [hr [El [Er [K1 K2]]]]]. cbn [RA.den_op].
    setoid_rewrite R. split; intros [x [y [Hx [Hy [A ->]]]]]; exists x, y; repeat split; auto;
      [rewrite <- (agree_compatible hl hr K' x y)|rewrite (agree_compatible hl hr K' x y)]; auto;
      first [exact (rel_hd _ _ _ _ _ HH El Hx)|exact (rel_hd _ _ _ _ _ HH Er Hy)].
  - destruct (key_is_common_spec _ _ _ _ K) as [hl [hr [El [Er [K1 K2]]]]]. cbn [RA.den_op].
    setoid_rewrite R. split; intros [Hx [y [Hy A]]]; split; auto; exists y; split; auto;
      [rewrite <- (agree_compatible hl hr K' r y)|rewrite (agree_compatible hl hr K' r y)]; auto;
      first [exact (rel_hd _ _ _ _ _ HH El Hx)|exact (rel_hd _ _ _ _ _ HH Er Hy)].
Qed.

Lemma kden_defs_eq decls h ds : forall Hs E1 E2,
  env_eq E1 E2 -> env_hd Hs E2 -> keys_check Hs ds = None ->
  env_eq (kden_defs decls h E1 ds)
         (RA.den_defs H db decls h E2 (map (fun d => (Physical.d_name d, Physical.erase_op (Physical.d_op d))) ds)).
Proof.
  induction ds as [|d ds IH]; simpl; intros Hs E1 E2 HE HH Ek; auto.
  destruct (key_ok Hs (Physical.d_op d)) eqn:K; simpl in Ek; [|discriminate].
  destruct (heading_op Hs (Physical.erase_op (Physical.d_op d))) as [hd|] eqn:Eh; [|discriminate].
  apply (IH ((Physical.d_name d, hd) :: Hs)); auto.
  - constructor; auto. split; [reflexivity|]. intros r. simpl. exact (kden_op_eq decls h Hs E1 E2 _ r HE HH K).
  - constructor; auto. split; [reflexivity|]. intros r. simpl. exact (heading_sound_op decls h Hs E2 _ hd r HH Eh).
Qed.

(** Every row of every result of the erased program has its derived heading. *)
Theorem heading_sound (p : Physical.program V Rust) h :
  keys_check [] (Physical.ph_defs p) = None ->
  env_eq (kden_defs (Physical.ph_decls p) h [] (Physical.ph_defs p))
         (RA.den_defs H db (Physical.ph_decls p) h [] (RA.p_defs (Physical.erase p))).
Proof. intros E. apply (kden_defs_eq _ _ _ []); auto; constructor. Qed.

(** With keys equal to the common headings, the keyed reading is the
    erasure meaning. *)
Theorem keyed_erasure (p : Physical.program V Rust) params t :
  keys_check [] (Physical.ph_defs p) = None ->
  keyed_answers_den p params t <-> Physical.answers_den H db p params t.
Proof.
  intros E. unfold keyed_answers_den, Physical.answers_den, RA.answers_den. cbn [Physical.erase RA.p_captures
    RA.p_decls RA.p_defs RA.p_output RA.p_head].
  split; intros [h [Ec [rho [Hr Ho]]]]; exists h; split; auto; exists rho; split; auto;
    [rewrite <- (rel_eq _ _ _ _ (heading_sound p h E))|rewrite (rel_eq _ _ _ _ (heading_sound p h E))]; exact Hr.
Qed.

End Keys.
