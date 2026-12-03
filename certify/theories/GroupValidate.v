(** * Validating a grouped plan

    A grouped CQ (a CQ_NF query [q] whose head is the tuple columns of the
    valuation, with key columns [kp] and head columns [gh], [Group.ganswers])
    against an RA′ plan whose output is a [group] (RA-Group).

    [validate_grouped_reason q kp gh p]:
    1. the last definition of [p] is its output, [g = group r by [keys]
       {aggs}]; the plan without it, with output [r] and head [CQ.head q]
       (the valuation columns), is [p_in];
    2. [keys] and the aggregate arguments, by position in [CQ.head q], and
       the output head of [p], by key or aggregate name ([Group.out_col]),
       are exactly [kp] and [gh]; aggregate names are distinct, are not keys
       and are all in the output head;
    3. the derived heading of [r] ([PhysicalKeys.heading_op]) is inside the
       valuation columns, and every valuation column outside it is a
       capture binder of [p] (a host value, constant over the valuations);
    4. [p_in] is accepted against [q] by [Validate.validate_reason].

    [validate_grouped_sound]: then [p]'s answers are the grouped answers of
    [q]: the groups of the rows of [r] are the groups of the tuples of
    [p_in] ([Group.group_bridge]), and [p_in] has the tuples of [q]. *)

From Stdlib Require Import List String Bool Arith Lia.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational Group NF Symbolic Validate.
From MiniLinq Require CQ RA Physical PhysicalKeys.

Local Open Scope string_scope.

Section Grouped.
Context {V Rust : Type} (H : Host V Rust) (reqb : Rust -> Rust -> bool).

Fixpoint ra_headings (Hs : list (string * list string)) (ds : list (string * RA.operator V Rust))
  : option (list (string * list string)) :=
  match ds with
  | [] => Some Hs
  | (n, op) :: ds' => hd <- PhysicalKeys.heading_op Hs op ;; ra_headings ((n, hd) :: Hs) ds'
  end.

Definition ra_split (p : RA.plan V Rust)
  : option (list (string * RA.operator V Rust) * string * list string * list aggregate) :=
  match rev (RA.p_defs p) with
  | (g, RA.Group r keys aggs) :: rds =>
      if String.eqb g (RA.p_output p) then Some (rev rds, r, keys, aggs) else None
  | _ => None
  end.

Definition plan_captured (p : RA.plan V Rust) : list string :=
  flat_map (fun c => match c with CapLet x _ => [x] | CapGuard _ => [] end) (RA.p_captures p).

Fixpoint distinct (l : list string) : bool :=
  match l with [] => true | x :: l' => negb (mem x l') && distinct l' end.

Definition validate_grouped_reason (q : CQ.program V Rust) (kp : list nat) (gh : list gcol)
    (p : RA.plan V Rust) : option string :=
  match ra_split p with
  | None => Some "the output definition is not a group"
  | Some (defs, r, keys, aggs) =>
      let cols := CQ.head (CQ.query_of q) in
      match mapM (fun k => pos_of k cols) keys, mapM (out_col keys aggs cols) (RA.p_head p) with
      | Some kp', Some gh' =>
          if negb (list_eqb Nat.eqb kp' kp) then Some "group keys differ"
          else if negb (list_eqb gcol_eqb gh' gh) then Some "grouped output differs"
          else if negb (distinct (map agg_name aggs)
                        && forallb (fun a => negb (mem (agg_name a) keys) && mem (agg_name a) (RA.p_head p)) aggs)
          then Some "aggregate names repeat, are keys, or are not output"
          else
            match ra_headings [] defs with
            | None => Some "heading not derived"
            | Some Hs =>
                match assoc Hs r with
                | None => Some "group input is not defined"
                | Some hs =>
                    if negb (forallb (fun k => mem k cols) hs &&
                             forallb (fun c => mem c hs || mem c (plan_captured p)) cols)
                    then Some "group input heading is not the valuation"
                    else validate_reason H reqb q (RA.Plan (RA.p_decls p) (RA.p_captures p) defs r cols)
                end
            end
      | _, _ => Some "group key, argument or output outside the valuation"
      end
  end.

(** ** Proofs *)

Lemma ra_split_spec p defs r keys aggs :
  ra_split p = Some (defs, r, keys, aggs) ->
  RA.p_defs p = (defs ++ [(RA.p_output p, RA.Group r keys aggs)])%list.
Proof.
  unfold ra_split. destruct (rev (RA.p_defs p)) as [|[g op] rds] eqn:E; [discriminate|].
  destruct op; try discriminate. destruct (String.eqb g (RA.p_output p)) eqn:Eg; [|discriminate].
  intros Es. inversion Es; subst. apply String.eqb_eq in Eg. subst g.
  rewrite <- (rev_involutive (RA.p_defs p)), E. simpl. reflexivity.
Qed.

Lemma distinct_NoDup l : distinct l = true -> NoDup l.
Proof.
  induction l as [|x l IH]; simpl; intros E; [constructor|].
  apply andb_true_iff in E as [E1 E2]. constructor; auto. intros Hx. apply mem_In in Hx. rewrite Hx in E1. discriminate.
Qed.

Lemma caps_keep h0 cs h g y :
  captures_eval H h0 cs = Some (h, g) -> lookup h0 y <> None -> lookup h y <> None.
Proof.
  revert h0 g. induction cs as [|[x e|e] cs IH]; simpl; intros h0 g E Hy.
  - inversion E; subst. exact Hy.
  - apply bind_some in E as [v [_ E]]. apply (IH _ _ E). rewrite NF.lookup_update.
    destruct (String.eqb y x); [discriminate|exact Hy].
  - apply bind_some in E as [b [_ E]]. apply bind_some in E as [[h' g'] [E' E]]. inversion E; subst.
    exact (IH _ _ E' Hy).
Qed.

Lemma caps_bind h0 cs h g x e :
  captures_eval H h0 cs = Some (h, g) -> In (CapLet x e) cs -> lookup h x <> None.
Proof.
  revert h0 g. induction cs as [|[y f|f] cs IH]; simpl; intros h0 g E Hin; [destruct Hin|..].
  - apply bind_some in E as [v [_ E]]. destruct Hin as [Hin|Hin].
    + inversion Hin; subst. apply (caps_keep _ _ _ _ _ E). rewrite NF.lookup_update, String.eqb_refl. discriminate.
    + exact (IH _ _ E Hin).
  - apply bind_some in E as [b [_ E]]. apply bind_some in E as [[h' g'] [E' E]]. inversion E; subst.
    destruct Hin as [Hin|Hin]; [discriminate|]. exact (IH _ _ E' Hin).
Qed.

Section Sound.
Context (db : database V).
Hypothesis Hreqb : forall a b, reqb a b = true -> a = b.
Hypothesis Hfvp : FreeVariablePreservation H.

Lemma den_defs_app decls h E ds1 ds2 :
  RA.den_defs H db decls h E (ds1 ++ ds2) = RA.den_defs H db decls h (RA.den_defs H db decls h E ds1) ds2.
Proof. revert E. induction ds1 as [|[n op] ds1 IH]; intros E; simpl; auto. Qed.

Lemma ra_headings_sound decls h ds : forall Hs E Hs',
  ra_headings Hs ds = Some Hs' -> PhysicalKeys.env_hd Hs E ->
  PhysicalKeys.env_hd Hs' (RA.den_defs H db decls h E ds).
Proof.
  induction ds as [|[n op] ds IH]; simpl; intros Hs E Hs' Eh HE; [inversion Eh; subst; exact HE|].
  apply bind_some in Eh as [hd [Ehd Eh]]. apply (IH _ _ _ Eh). constructor; [|exact HE].
  split; [reflexivity|]. intros r Hr. exact (PhysicalKeys.heading_sound_op H db decls h Hs E op hd r HE Ehd Hr).
Qed.

Lemma validate_reason_captures q p :
  validate_reason H reqb q p = None -> RA.p_captures p = CQ.captures (CQ.query_of q).
Proof.
  unfold validate_reason. intros E.
  destruct (list_eqb decl_eqb (RA.p_decls p) (CQ.decls q)); cbn -[nf_equiv Written.written sym_plan] in E; [|discriminate].
  destruct (list_eqb (capture_eqb reqb) (RA.p_captures p) (CQ.captures (CQ.query_of q))) eqn:Ec;
    cbn -[nf_equiv Written.written sym_plan] in E; [|discriminate].
  apply (list_eqb_sound _ (capture_eqb_sound reqb Hreqb)) in Ec. exact Ec.
Qed.

Lemma validate_reason_decls q p :
  validate_reason H reqb q p = None -> RA.p_decls p = CQ.decls q.
Proof.
  unfold validate_reason. intros E.
  destruct (list_eqb decl_eqb (RA.p_decls p) (CQ.decls q)) eqn:Ed; cbn -[nf_equiv Written.written sym_plan] in E; [|discriminate].
  apply (list_eqb_sound _ decl_eqb_sound) in Ed. exact Ed.
Qed.

Lemma validate_grouped_parts q kp gh p :
  validate_grouped_reason q kp gh p = None ->
  RA.p_captures p = CQ.captures (CQ.query_of q) /\ RA.p_decls p = CQ.decls q.
Proof.
  unfold validate_grouped_reason. intros E.
  destruct (ra_split p) as [[[[defs r] keys] aggs]|]; [|discriminate].
  destruct (mapM _ keys); [|discriminate]. destruct (mapM _ (RA.p_head p)); [|discriminate].
  destruct (list_eqb _ _ _); simpl in E; [|discriminate].
  destruct (list_eqb _ _ _); simpl in E; [|discriminate].
  destruct (_ && _); simpl in E; [|discriminate].
  destruct (ra_headings [] defs); [|discriminate]. destruct (assoc _ r); [|discriminate].
  destruct (_ && _); simpl in E; [|discriminate].
  split; [exact (validate_reason_captures _ _ E)|exact (validate_reason_decls _ _ E)].
Qed.

Theorem validate_grouped_sound q kp gh p :
  validate_grouped_reason q kp gh p = None ->
  forall db_ok : db_wf (CQ.decls q) db = true,
  forall params t,
    RA.answers_den H db p params t <->
    (exists h, captures_eval H params (CQ.captures (CQ.query_of q)) = Some (h, true)) /\
    ganswers H (CQ.answers_den H db q params) kp gh t.
Proof.
  unfold validate_grouped_reason. intros E Hwf params t.
  destruct (ra_split p) as [[[[defs r] keys] aggs]|] eqn:Es; [|discriminate].
  set (cols := CQ.head (CQ.query_of q)) in *.
  destruct (mapM (fun k => pos_of k cols) keys) as [kp'|] eqn:Ekp; [|discriminate].
  destruct (mapM (out_col keys aggs cols) (RA.p_head p)) as [gh'|] eqn:Egh; [|discriminate].
  destruct (list_eqb Nat.eqb kp' kp) eqn:C1; simpl in E; [|discriminate].
  apply (list_eqb_sound _ (fun a b => proj1 (Nat.eqb_eq a b))) in C1. subst kp'.
  destruct (list_eqb gcol_eqb gh' gh) eqn:C2; simpl in E; [|discriminate].
  apply (list_eqb_sound _ gcol_eqb_sound) in C2. subst gh'.
  destruct (distinct (map agg_name aggs) &&
            forallb (fun a => negb (mem (agg_name a) keys) && mem (agg_name a) (RA.p_head p)) aggs) eqn:C3;
    simpl in E; [|discriminate].
  apply andb_true_iff in C3 as [Nd C3]. apply distinct_NoDup in Nd. rewrite forallb_forall in C3.
  destruct (ra_headings [] defs) as [Hs|] eqn:Ehs; [|discriminate].
  destruct (assoc Hs r) as [hs|] eqn:Ehr; [|discriminate].
  destruct (forallb (fun k => mem k cols) hs && forallb (fun c => mem c hs || mem c (plan_captured p)) cols) eqn:C4;
    simpl in E; [|discriminate].
  apply andb_true_iff in C4 as [C4 C5]. rewrite forallb_forall in C4, C5.
  set (p_in := RA.Plan (RA.p_decls p) (RA.p_captures p) defs r cols) in *.
  pose proof (validate_reason_captures q p_in E) as Ecaps. simpl in Ecaps.
  assert (Hin : forall u, RA.answers_den H db p_in params u <-> CQ.answers_den H db q params u).
  { apply (validate_sound H reqb Hreqb Hfvp q p_in); [unfold validate; rewrite E; reflexivity|exact Hwf]. }
  assert (HT : forall h, captures_eval H params (CQ.captures (CQ.query_of q)) = Some (h, true) ->
    forall u, (exists x, RA.rel (RA.den_defs H db (RA.p_decls p) h [] defs) r x /\ output h cols x = Some u)
              <-> CQ.answers_den H db q params u).
  { intros h Eh u. rewrite <- Hin. unfold RA.answers_den. simpl. rewrite Ecaps. split.
    - intros [x [Hx Ex]]. exists h. split; [exact Eh|]. exists x. split; auto.
    - intros [h' [Eh' [x [Hx Ex]]]]. rewrite Eh in Eh'. injection Eh' as <-. exists x. auto. }
  pose proof (ra_split_spec p defs r keys aggs Es) as Edefs.
  unfold RA.answers_den at 1. rewrite Edefs. setoid_rewrite den_defs_app. cbn [RA.den_defs].
  unfold RA.rel at 1. cbn [assoc]. rewrite String.eqb_refl. cbn [RA.den_op]. rewrite Ecaps.
  split.
  - intros [h [Eh Hg]]. split; [exists h; exact Eh|].
    set (Er := RA.den_defs H db (RA.p_decls p) h [] defs) in *.
    assert (HE : PhysicalKeys.env_hd Hs Er) by (apply (ra_headings_sound _ _ _ [] [] Hs Ehs); constructor).
    rewrite (group_bridge H h (RA.rel Er r) keys aggs cols hs kp (RA.p_head p) gh) in Hg.
    + exact (proj1 (ganswers_ext H _ _ kp gh t (HT h Eh)) Hg).
    + intros x Hx. exact (PhysicalKeys.rel_hd _ _ _ _ _ HE Ehr Hx).
    + intros k Hk. apply mem_In. apply C4. exact Hk.
    + intros x Hx. apply mapM_total. intros c Hc. specialize (C5 c Hc). apply orb_true_iff in C5 as [M|M].
      * apply mem_In in M. destruct (lookup_dom_some x c (proj2 (PhysicalKeys.rel_hd _ _ _ _ _ HE Ehr Hx c) M)) as [v Ev].
        exists v. rewrite Ev. reflexivity.
      * apply mem_In in M. unfold plan_captured in M. apply in_flat_map in M as [cp [Hcp Mc]].
        destruct cp as [y e|e]; [|destruct Mc]. destruct Mc as [<-|[]].
        rewrite Ecaps in Hcp. destruct (lookup h y) as [v|] eqn:Ev; [|exfalso; exact (caps_bind _ _ _ _ _ _ Eh Hcp Ev)].
        destruct (lookup x y); eauto.
    + exact Ekp.
    + exact Nd.
    + intros a Ha. specialize (C3 a Ha). apply andb_true_iff in C3 as [D _]. apply negb_true_iff in D.
      intros M. apply mem_In in M. congruence.
    + intros a Ha. specialize (C3 a Ha). apply andb_true_iff in C3 as [_ M]. apply mem_In. exact M.
    + exact Egh.
  - intros [[h Eh] Hg]. exists h. split; [exact Eh|].
    set (Er := RA.den_defs H db (RA.p_decls p) h [] defs) in *.
    assert (HE : PhysicalKeys.env_hd Hs Er) by (apply (ra_headings_sound _ _ _ [] [] Hs Ehs); constructor).
    apply (group_bridge H h (RA.rel Er r) keys aggs cols hs kp (RA.p_head p) gh).
    + intros x Hx. exact (PhysicalKeys.rel_hd _ _ _ _ _ HE Ehr Hx).
    + intros k Hk. apply mem_In. apply C4. exact Hk.
    + intros x Hx. apply mapM_total. intros c Hc. specialize (C5 c Hc). apply orb_true_iff in C5 as [M|M].
      * apply mem_In in M. destruct (lookup_dom_some x c (proj2 (PhysicalKeys.rel_hd _ _ _ _ _ HE Ehr Hx c) M)) as [v Ev].
        exists v. rewrite Ev. reflexivity.
      * apply mem_In in M. unfold plan_captured in M. apply in_flat_map in M as [cp [Hcp Mc]].
        destruct cp as [y e|e]; [|destruct Mc]. destruct Mc as [<-|[]].
        rewrite Ecaps in Hcp. destruct (lookup h y) as [v|] eqn:Ev; [|exfalso; exact (caps_bind _ _ _ _ _ _ Eh Hcp Ev)].
        destruct (lookup x y); eauto.
    + exact Ekp.
    + exact Nd.
    + intros a Ha. specialize (C3 a Ha). apply andb_true_iff in C3 as [D _]. apply negb_true_iff in D.
      intros M. apply mem_In in M. congruence.
    + intros a Ha. specialize (C3 a Ha). apply andb_true_iff in C3 as [_ M]. apply mem_In. exact M.
    + exact Egh.
    + exact (proj2 (ganswers_ext H _ _ kp gh t (HT h Eh)) Hg).
Qed.

End Sound.
End Grouped.
