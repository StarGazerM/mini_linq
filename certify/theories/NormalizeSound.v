(** * Soundness of the normaliser: [normalize_sound]

    If [normalize s = NOk q] then, for every database and every parameter row
    under which the host-once captures of [q] evaluate (the Rust they run does
    not panic: Total functional Rust, denotation.tex:101-104), the CQ_NF
    program [q] and the surface program [s] have the same answers.

    The proof is a simulation: a surface row and a CQ_NF row are related
    ([Rel]) when they agree on every surface name except the hoisted capture
    names, which the CQ_NF side reads from the host instead.  Names generated
    by normalisation are never surface names. *)

From Stdlib Require Import List String Bool Arith Lia.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational Group Surface Normalize.
From MiniLinq Require CQ NF.

(** ** Boolean checks and rows *)

Lemma mem_false x l : mem x l = false <-> ~ In x l.
Proof.
  rewrite <- mem_In. destruct (mem x l); split; auto; try discriminate. intros C. exfalso. auto.
Qed.

Lemma disjointb_spec a b : disjointb a b = true <-> (forall x, In x a -> ~ In x b).
Proof.
  unfold disjointb. rewrite forallb_forall. split; intros Hd x Hx.
  - specialize (Hd x Hx). apply negb_true_iff, mem_false in Hd. exact Hd.
  - apply negb_true_iff, mem_false. auto.
Qed.

Lemma validb_spec Bs K xs : validb Bs K xs = true <-> (forall x, In x xs -> In x K -> In x Bs).
Proof.
  unfold validb. rewrite forallb_forall. split; intros Hv x Hx.
  - specialize (Hv x Hx). intros Hk. apply mem_In in Hk. rewrite Hk in Hv. apply mem_In. exact Hv.
  - specialize (Hv x Hx). destruct (mem x K) eqn:Ek; simpl; auto.
    apply mem_In. apply Hv. apply mem_In. exact Ek.
Qed.

Lemma hostb_spec Bs K xs :
  hostb Bs K xs = true <-> (forall x, In x xs -> (In x K -> In x Bs) /\ (~ In x K -> ~ In x Bs)).
Proof.
  unfold hostb. rewrite forallb_forall. split; intros Hv x Hx; specialize (Hv x Hx).
  - destruct (mem x K) eqn:Ek.
    + apply mem_In in Ek. split; [intros _; apply mem_In; exact Hv|intros C; contradiction].
    + apply mem_false in Ek. apply negb_true_iff, mem_false in Hv. split; [intros C; contradiction|auto].
  - destruct (mem x K) eqn:Ek.
    + apply mem_In in Ek. apply mem_In. apply (proj1 Hv Ek).
    + apply mem_false in Ek. apply negb_true_iff, mem_false. apply (proj2 Hv Ek).
Qed.

Lemma nodupb_NoDup l : nodupb l = true -> NoDup l.
Proof.
  induction l as [|x l IH]; simpl; intros E; constructor.
  - apply andb_true_iff in E as [E _]. apply negb_true_iff, mem_false in E. exact E.
  - apply andb_true_iff in E as [_ E]. auto.
Qed.

Lemma In_dom {V} (r : row V) x : In x (dom r) <-> lookup r x <> None.
Proof.
  induction r as [|[y v] r IH]; simpl; [tauto|].
  destruct (String.eqb x y) eqn:E.
  - apply String.eqb_eq in E. subst. split; [discriminate|auto].
  - apply String.eqb_neq in E. rewrite <- IH. split; [intros [->|Hx]; [congruence|auto]|auto].
Qed.

Definition domeq {V} (rho : row V) (S : list string) : Prop := forall x, In x S <-> lookup rho x <> None.

Lemma kleisli_app {V Rust} (F : CQ.item V Rust -> row V -> row V -> Prop) a b rho r :
  CQ.kleisli F (a ++ b) rho r <-> exists m, CQ.kleisli F a rho m /\ CQ.kleisli F b m r.
Proof.
  revert rho. induction a as [|i a IH]; intros rho; simpl.
  - split; [intros Hb; exists rho; auto|intros [m [-> Hb]]; exact Hb].
  - split.
    + intros [r' [Hi Hr]]. apply IH in Hr as [m [Ha Hb]]. exists m. split; [exists r'; auto|auto].
    + intros [m [[r' [Hi Ha]] Hb]]. exists r'. split; auto. apply IH. eauto.
Qed.

Lemma binders_out_app {V Rust} (a b : list (CQ.item V Rust)) :
  binders_out (a ++ b) = binders_out a ++ binders_out b.
Proof. unfold binders_out. apply flat_map_app. Qed.

Lemma nbind_ok' {A B} (m : nres A) (f : A -> nres B) b :
  nbind m f = NOk b -> exists a, m = NOk a /\ f a = NOk b.
Proof. destruct m; simpl; eauto; discriminate. Qed.

Ltac nb H := apply nbind_ok' in H as [? [? H]].

Ltac nbn E a Ha := apply nbind_ok' in E as [a [Ha E]].

Ltac inclt := let z := fresh "z" in let Hz := fresh "Hz" in
  intros z Hz; simpl in *; rewrite ?app_nil_r, ?in_app_iff in *; simpl in *;
  rewrite ?in_app_iff in *; simpl in *; tauto.

(** ** Captures: a capture list whose captures read only earlier binders *)

Section Captures.
Context {V Rust : Type} (H : Host V Rust).
Hypothesis Hfvp : FreeVariablePreservation H.

Lemma captures_eval_app h0 a b :
  captures_eval H h0 (a ++ b) =
  match captures_eval H h0 a with
  | Some (h1, g1) => match captures_eval H h1 b with Some (h2, g2) => Some (h2, g1 && g2) | None => None end
  | None => None
  end.
Proof.
  revert h0. induction a as [|[x e|e] a IH]; intros h0; simpl.
  - destruct (captures_eval H h0 b) as [[h2 g2]|]; auto.
  - destruct (rust_value H e (lookup h0)); simpl; auto.
  - destruct (rust_test H e (lookup h0)) as [c|]; simpl; auto.
    rewrite IH. destruct (captures_eval H h0 a) as [[h1 g1]|]; simpl; auto.
    destruct (captures_eval H h1 b) as [[h2 g2]|]; simpl; auto. rewrite andb_assoc. reflexivity.
Qed.

Lemma caps_closedb_app a b : caps_closedb H (a ++ b) = true -> caps_closedb H b = true.
Proof.
  induction a as [|c a IH]; simpl; auto. intros E. apply andb_true_iff in E as [_ E].
  (* the first conjunct of [caps_closedb] mentions the whole suffix; drop it *)
  revert E. clear IH. revert b. induction a as [|d a IH]; intros b E; simpl in *; auto.
  apply andb_true_iff in E as [_ E]. auto.
Qed.

Definition capsem (h : row V) (x : string) (e : Rust) : Prop :=
  exists v, lookup h x = Some v /\ rust_value H e (lookup h) = Some v.

Lemma caps_fix cs : forall h0 hf g,
  NoDup (flat_map cap_binder cs) -> caps_closedb H cs = true ->
  captures_eval H h0 cs = Some (hf, g) ->
  (forall x e, In (CapLet x e) cs -> capsem hf x e) /\
  (g = true <-> forall e, In (CapGuard e) cs -> rust_test H e (lookup hf) = Some true) /\
  (forall y, ~ In y (flat_map cap_binder cs) -> lookup hf y = lookup h0 y).
Proof.
  induction cs as [|[x e|e] cs IH]; intros h0 hf g Nd Cl E; simpl in *.
  - inversion E; subst. split; [intros ? ? []|]. split; [split; [intros _ ? []|auto]|auto].
  - apply andb_true_iff in Cl as [Cx Cl]. rewrite disjointb_spec in Cx.
    destruct (rust_value H e (lookup h0)) as [v|] eqn:Ev; simpl in E; [|discriminate].
    inversion Nd as [|? ? Nx Nd']; subst.
    destruct (IH _ _ _ Nd' Cl E) as [Ha [Hg Hc]].
    assert (Hfx : lookup hf x = Some v).
    { rewrite Hc by exact Nx. rewrite NF.lookup_update, String.eqb_refl. reflexivity. }
    assert (Hagree : forall y, In y (rust_fv H e) -> lookup hf y = lookup h0 y).
    { intros y Hy. assert (Ny : ~ In y (x :: flat_map cap_binder cs)) by (apply Cx; exact Hy).
      rewrite Hc by (intros C; apply Ny; right; exact C).
      rewrite NF.lookup_update. destruct (String.eqb y x) eqn:Eyx; auto.
      apply String.eqb_eq in Eyx. subst. exfalso. apply Ny. left. reflexivity. }
    split; [|split].
    + intros y f [Hin|Hin].
      * inversion Hin; subst. exists v. split; auto. rewrite <- Ev.
        apply (proj1 (Hfvp f (lookup hf) (lookup h0) Hagree)).
      * auto.
    + rewrite Hg. split; intros Hall f Hf; [destruct Hf as [Hf|Hf]; [discriminate|auto]|apply Hall; right; auto].
    + intros y Ny. rewrite Hc by (intros C; apply Ny; right; exact C).
      rewrite NF.lookup_update. destruct (String.eqb y x) eqn:Eyx; auto.
      apply String.eqb_eq in Eyx. subst. exfalso. apply Ny. left. reflexivity.
  - apply andb_true_iff in Cl as [Cx Cl]. rewrite disjointb_spec in Cx.
    destruct (rust_test H e (lookup h0)) as [b|] eqn:Eb; simpl in E; [|discriminate].
    destruct (captures_eval H h0 cs) as [[h1 g1]|] eqn:E1; simpl in E; [|discriminate].
    inversion E; subst.
    destruct (IH _ _ _ Nd Cl E1) as [Ha [Hg Hc]].
    assert (Ht : rust_test H e (lookup hf) = Some b).
    { rewrite <- Eb. apply (proj1 (proj2 (Hfvp e (lookup hf) (lookup h0) (fun y Hy => Hc y (Cx y Hy))))). }
    split; [intros y f [Hin|Hin]; [discriminate|auto]|split; auto].
    rewrite andb_true_iff, Hg. split.
    + intros [-> Hall] f [Hin|Hin]; [inversion Hin; subst; exact Ht|auto].
    + intros Hall. split.
      * specialize (Hall e (or_introl eq_refl)). congruence.
      * intros f Hf. apply Hall. right. exact Hf.
Qed.

End Captures.

(** ** Atom rows: binding a tuple as a function of the incoming row *)

Section AtomRows.
Context {V Rust : Type}.

Fixpoint sx (args : list (sarg V Rust)) (t : list V) (rho : row V) : row V :=
  match args, t with
  | SAName x :: a', v :: t' =>
      sx a' t' (match lookup rho x with Some _ => rho | None => update rho x v end)
  | _ :: a', _ :: t' => sx a' t' rho
  | _, _ => rho
  end.

Fixpoint sconds (args : list (sarg V Rust)) (t : list V) (r : row V) : Prop :=
  match args, t with
  | [], [] => True
  | SAName x :: a', v :: t' => lookup r x = Some v /\ sconds a' t' r
  | SALit c :: a', v :: t' => c = v /\ sconds a' t' r
  | _ :: a', _ :: t' => sconds a' t' r
  | _, _ => False
  end.

Fixpoint sfirst (args : list (sarg V Rust)) (t : list V) (y : string) : option V :=
  match args, t with
  | SAName x :: a', v :: t' => if String.eqb x y then Some v else sfirst a' t' y
  | _ :: a', _ :: t' => sfirst a' t' y
  | _, _ => None
  end.

Definition snames (args : list (sarg V Rust)) : list string :=
  flat_map (fun a => match a with SAName x => [x] | _ => [] end) args.

Lemma sx_lookup args : forall t rho y,
  lookup (sx args t rho) y = match lookup rho y with Some w => Some w | None => sfirst args t y end.
Proof.
  induction args as [|a args IH]; intros [|v t] rho y; simpl;
    try (destruct a; simpl); try (destruct (lookup rho y); reflexivity).
  all: rewrite IH; try reflexivity.
  destruct (lookup rho x) as [w|] eqn:Ex.
  - destruct (lookup rho y) eqn:Ey; auto. destruct (String.eqb x y) eqn:Exy; auto.
    apply String.eqb_eq in Exy. subst. congruence.
  - rewrite NF.lookup_update. destruct (String.eqb y x) eqn:Eyx.
    + apply String.eqb_eq in Eyx. subst. rewrite Ex, String.eqb_refl. reflexivity.
    + destruct (lookup rho y); auto. rewrite String.eqb_sym, Eyx. reflexivity.
Qed.

Lemma sx_keep args t rho y w : lookup rho y = Some w -> lookup (sx args t rho) y = Some w.
Proof. intros E. rewrite sx_lookup, E. reflexivity. Qed.

Lemma sbind_iff args : forall t rho r, sbind args t rho r <-> r = sx args t rho /\ sconds args t r.
Proof.
  induction args as [|a args IH]; intros t rho r; destruct t as [|v t].
  - simpl. split; [intros ->; auto|intros [-> _]; auto].
  - simpl. split; [intros []|intros [_ []]].
  - destruct a; simpl; split; [intros []|intros [_ []]|intros []|intros [_ []]|intros []|intros [_ []]|intros []|intros [_ []]].
  - destruct a as [x| |c|e]; simpl.
    + destruct (lookup rho x) as [w|] eqn:Ex.
      * rewrite !IH. split.
        -- intros [[Ew [-> Hc]]|[En _]]; [|discriminate]. inversion Ew; subst.
           split; auto. split; auto. apply sx_keep. exact Ex.
        -- intros [-> [Hx Hc]]. left. rewrite (sx_keep _ _ _ _ _ Ex) in Hx. split; auto.
      * rewrite !IH. split.
        -- intros [[Ew _]|[_ [-> Hc]]]; [discriminate|]. split; auto. split; auto.
           apply sx_keep. rewrite NF.lookup_update, String.eqb_refl. reflexivity.
        -- intros [-> [_ Hc]]. right. auto.
    + apply IH.
    + rewrite IH. split; [intros [-> [-> Hc]]|intros [-> [-> Hc]]]; auto.
    + apply IH.
Qed.

Lemma sconds_len args : forall t r, sconds args t r -> List.length args = List.length t.
Proof.
  induction args as [|a args IH]; intros [|v t] r; simpl; try (destruct a); try tauto;
    intros Hc; f_equal; try (apply (IH t r); tauto).
Qed.

Lemma sfirst_some args : forall t y, List.length args = List.length t ->
  (sfirst args t y <> None <-> In y (snames args)).
Proof.
  induction args as [|a args IH]; intros [|v t] y Hl; simpl in *; try discriminate; [tauto|].
  inversion Hl as [Hl']. destruct a; simpl; try (apply IH; exact Hl').
  destruct (String.eqb x y) eqn:E.
  - apply String.eqb_eq in E. subst. split; [auto|discriminate].
  - apply String.eqb_neq in E. rewrite IH by exact Hl'. split; [auto|intros [C|C]; [congruence|auto]].
Qed.

Lemma sfirst_none args t y : ~ In y (snames args) -> sfirst args t y = None.
Proof.
  revert t. induction args as [|a args IH]; intros [|v t] Hy; [reflexivity|reflexivity|destruct a; reflexivity|].
  destruct a as [x| |c|e]; simpl in *; try (apply IH; tauto).
  destruct (String.eqb x y) eqn:E; [|apply IH; tauto].
  apply String.eqb_eq in E. subst. exfalso. auto.
Qed.

(** CQ atoms ([CQ.atom_den]).  The normaliser's atoms have no closed
    restriction ([AClosed]: A-DomainLiteral codes, [Domain.v]). *)
Definition noclosed (args : list (CQ.atom_arg V Rust)) : bool :=
  forallb (fun a => match a with CQ.AClosed _ => false | _ => true end) args.

Fixpoint cx (args : list (CQ.atom_arg V Rust)) (t : list V) (rho : row V) : row V :=
  match args, t with
  | CQ.AVar x :: a', v :: t' =>
      cx a' t' (match lookup rho x with Some _ => rho | None => update rho x v end)
  | _ :: a', _ :: t' => cx a' t' rho
  | _, _ => rho
  end.

Fixpoint cconds (args : list (CQ.atom_arg V Rust)) (t : list V) (r : row V) : Prop :=
  match args, t with
  | [], [] => True
  | CQ.AVar x :: a', v :: t' => lookup r x = Some v /\ cconds a' t' r
  | CQ.ALit c :: a', v :: t' => c = v /\ cconds a' t' r
  | _, _ => False
  end.

Fixpoint cfirst (args : list (CQ.atom_arg V Rust)) (t : list V) (y : string) : option V :=
  match args, t with
  | CQ.AVar x :: a', v :: t' => if String.eqb x y then Some v else cfirst a' t' y
  | _ :: a', _ :: t' => cfirst a' t' y
  | _, _ => None
  end.

Definition cnames (args : list (CQ.atom_arg V Rust)) : list string :=
  flat_map (fun a => match a with CQ.AVar x => [x] | _ => [] end) args.

Lemma cx_lookup args : forall t rho y,
  lookup (cx args t rho) y = match lookup rho y with Some w => Some w | None => cfirst args t y end.
Proof.
  induction args as [|a args IH]; intros [|v t] rho y; simpl;
    try (destruct a); simpl; try (destruct (lookup rho y); reflexivity).
  all: rewrite IH; try reflexivity.
  destruct (lookup rho x) as [w|] eqn:Ex.
  - destruct (lookup rho y) eqn:Ey; auto. destruct (String.eqb x y) eqn:Exy; auto.
    apply String.eqb_eq in Exy. subst. congruence.
  - rewrite NF.lookup_update. destruct (String.eqb y x) eqn:Eyx.
    + apply String.eqb_eq in Eyx. subst. rewrite Ex, String.eqb_refl. reflexivity.
    + destruct (lookup rho y); auto. rewrite String.eqb_sym, Eyx. reflexivity.
Qed.

Lemma cx_keep args t rho y w : lookup rho y = Some w -> lookup (cx args t rho) y = Some w.
Proof. intros E. rewrite cx_lookup, E. reflexivity. Qed.

Lemma atom_den_iff (H : Host V Rust) h args : noclosed args = true ->
  forall t rho r, CQ.atom_den H h args t rho r <-> r = cx args t rho /\ cconds args t r.
Proof.
  induction args as [|a args IH]; intros Nc t rho r; destruct t as [|v t].
  - simpl. split; [intros ->; auto|intros [-> _]; auto].
  - simpl. split; [intros []|intros [_ []]].
  - destruct a; simpl; split; first [intros [_ []] | intros []].
  - destruct a as [x|c|e]; simpl in Nc; [| |discriminate]; simpl.
    + destruct (lookup rho x) as [w|] eqn:Ex.
      * rewrite !(IH Nc). split.
        -- intros [[Ew [-> Hc]]|[En _]]; [|discriminate]. inversion Ew; subst.
           split; auto. split; auto. apply cx_keep. exact Ex.
        -- intros [-> [Hx Hc]]. left. rewrite (cx_keep _ _ _ _ _ Ex) in Hx. split; auto.
      * rewrite !(IH Nc). split.
        -- intros [[Ew _]|[_ [-> Hc]]]; [discriminate|]. split; auto. split; auto.
           apply cx_keep. rewrite NF.lookup_update, String.eqb_refl. reflexivity.
        -- intros [-> [_ Hc]]. right. auto.
    + rewrite (IH Nc). split; [intros [-> [-> Hc]]|intros [-> [-> Hc]]]; auto.
Qed.

Lemma cconds_len args : forall t r, cconds args t r -> List.length args = List.length t.
Proof.
  induction args as [|a args IH]; intros [|v t] r; simpl; try (destruct a); try tauto;
    intros Hc; f_equal; apply (IH t r); tauto.
Qed.

Lemma cfirst_some args : forall t y, List.length args = List.length t ->
  (cfirst args t y <> None <-> In y (cnames args)).
Proof.
  induction args as [|a args IH]; intros [|v t] y Hl; simpl in *; try discriminate; [tauto|].
  inversion Hl as [Hl']. destruct a; simpl; try (apply IH; exact Hl').
  destruct (String.eqb x y) eqn:E.
  - apply String.eqb_eq in E. subst. split; [auto|discriminate].
  - apply String.eqb_neq in E. rewrite IH by exact Hl'. split; [auto|intros [C|C]; [congruence|auto]].
Qed.

Lemma cfirst_none args t y : ~ In y (cnames args) -> cfirst args t y = None.
Proof.
  revert t. induction args as [|a args IH]; intros [|v t] Hy; [reflexivity|reflexivity|destruct a; reflexivity|].
  destruct a as [x|c|e]; simpl in *; try (apply IH; tauto).
  destruct (String.eqb x y) eqn:E; [|apply IH; tauto].
  apply String.eqb_eq in E. subst. exfalso. auto.
Qed.

(** Conditions on the names already bound in the incoming row. *)
Fixpoint cbound (args : list (CQ.atom_arg V Rust)) (t : list V) (rho : row V) : Prop :=
  match args, t with
  | [], [] => True
  | CQ.AVar a :: a', v :: t' => (forall w, lookup rho a = Some w -> w = v) /\ cbound a' t' rho
  | CQ.ALit c :: a', v :: t' => c = v /\ cbound a' t' rho
  | _, _ => False
  end.

Lemma cbound_ext args : forall t r1 r2, (forall b, In b (cnames args) -> lookup r1 b = lookup r2 b) ->
  cbound args t r1 -> cbound args t r2.
Proof.
  induction args as [|a args IH]; intros [|v t] r1 r2 Ha; simpl; try (destruct a); auto.
  - intros [Hw Hc]. split; [|apply (IH t r1); [intros b Hb; apply Ha; right; auto|auto]].
    intros w Ew. apply Hw. rewrite Ha by (left; reflexivity). exact Ew.
  - intros [Hw Hc]. split; auto. apply (IH t r1); auto.
Qed.

Lemma cconds_cx args : forall t rho, NoDup (cnames args) -> cbound args t rho -> cconds args t (cx args t rho).
Proof.
  induction args as [|a args IH]; intros [|v t] rho Nd; simpl; try (destruct a); simpl in *; auto.
  - inversion Nd as [|? ? Nx Nd']; subst. intros [Hw Hc].
    destruct (lookup rho x) as [w|] eqn:Ex.
    + split; [rewrite (cx_keep _ _ _ _ _ Ex); f_equal; apply Hw; reflexivity|]. apply IH; auto.
    + split; [apply cx_keep; rewrite NF.lookup_update, String.eqb_refl; reflexivity|].
      apply IH; auto. apply (cbound_ext _ _ rho); auto.
      intros b Hb. rewrite NF.lookup_update. destruct (String.eqb b x) eqn:Ebx; auto.
      apply String.eqb_eq in Ebx. subst. contradiction.
  - intros [Hc Hb]. split; auto.
Qed.

End AtomRows.

(** ** [where]: the parser's normalisation keeps the meaning *)

Section Parse.
Context {V Rust : Type} (H : Host V Rust) (h rho : row V).

Fixpoint scons_den (c : scons V Rust) : Prop :=
  match c with
  | SCCmp x op r =>
      exists a b, env h rho x = Some a /\ sterm_value H h rho r = Some b /\ cmp_den H op a b
  | SCBetween x lo hi =>
      exists a l u, env h rho x = Some a /\ sterm_value H h rho lo = Some l /\
               sterm_value H h rho hi = Some u /\ v_leb H l a = true /\ v_leb H a u = true
  | SCIn x vs => exists a, env h rho x = Some a /\ exists v, In v vs /\ a = v
  | SCOr bs => any_P (all_P scons_den) bs
  end.

Lemma all_P_app {A} (P : A -> Prop) a b : all_P P (a ++ b) <-> all_P P a /\ all_P P b.
Proof. induction a as [|x a IH]; simpl; [tauto|]. rewrite IH. tauto. Qed.

Lemma any_P_app {A} (P : A -> Prop) a b : any_P P (a ++ b) <-> any_P P a \/ any_P P b.
Proof. induction a as [|x a IH]; simpl; [tauto|]. rewrite IH. tauto. Qed.

Lemma compact_step (c : scons V Rust) rest :
  compact (c :: rest) =
  match c, rest with
  | SCCmp x CGe lo, SCCmp y CLe hi :: rest' =>
      if String.eqb x y then SCBetween x lo hi :: compact rest' else c :: compact rest
  | _, _ => c :: compact rest
  end.
Proof. reflexivity. Qed.

Lemma compact_den_n n : forall l : list (scons V Rust), List.length l <= n ->
  (all_P scons_den (compact l) <-> all_P scons_den l).
Proof.
  induction n as [|n IH]; intros l Hl.
  - destruct l; simpl in *; [tauto|lia].
  - destruct l as [|c l]; [simpl; tauto|]. simpl in Hl.
    assert (Hnext : all_P scons_den (c :: compact l) <-> all_P scons_den (c :: l)).
    { cbn [all_P]. rewrite IH by lia. tauto. }
    rewrite compact_step.
    destruct c as [x op lo| | |]; try exact Hnext.
    destruct op; try exact Hnext.
    destruct l as [|d l]; try exact Hnext.
    destruct d as [y op' hi| | |]; try exact Hnext.
    destruct op'; try exact Hnext.
    destruct (String.eqb x y) eqn:Exy; [|exact Hnext].
    apply String.eqb_eq in Exy. subst. cbn [all_P]. simpl in Hl. rewrite IH by lia. cbn [scons_den cmp_den].
    split.
    + intros [[a [lv [u [Ea [El [Eu [H1 H2]]]]]]] Hr]. split; [exists a, lv; auto|]. split; auto.
      exists a, u. auto.
    + intros [[a [lv [Ea [El H1]]]] [[a' [u [Ea' [Eu H2]]]] Hr]]. rewrite Ea in Ea'. inversion Ea'; subst.
      split; auto. exists a', lv, u. auto.
Qed.

Lemma compact_den l : all_P scons_den (compact l) <-> all_P scons_den l.
Proof. apply (compact_den_n (List.length l)). lia. Qed.

Lemma lm_item_den b x vs : lm_item b = Some (x, vs) ->
  (all_P scons_den b <-> exists a, env h rho x = Some a /\ exists v, In v vs /\ a = v).
Proof.
  destruct b as [|c [|d b]]; simpl; try discriminate.
  2: { intros E. exfalso. destruct c as [y op r| | |]; try discriminate; destruct op, r; discriminate. }
  destruct c as [y op r| |y ws|]; try discriminate.
  - destruct op; try discriminate. destruct r as [|v|]; try discriminate.
    intros E. inversion E; subst. simpl. split.
    + intros [[a [b [Ea [Eb Hab]]]] _]. exists a. split; auto. exists v. split; [left; reflexivity|]. simpl in Hab. congruence.
    + intros [a [Ea [w [[Hw|[]] Haw]]]]. subst. split; auto. exists w, w. auto.
  - intros E. inversion E; subst. simpl. tauto.
Qed.

Lemma lm_den bs : forall x vs, lm bs = Some (x, vs) ->
  (any_P (all_P scons_den) bs <-> exists a, env h rho x = Some a /\ exists v, In v vs /\ a = v).
Proof.
  induction bs as [|b bs IH]; intros x vs E; [discriminate|].
  destruct bs as [|b2 bs].
  - simpl in *. rewrite (lm_item_den b x vs E). tauto.
  - change (lm (b :: b2 :: bs)) with
      (match lm_item b, lm (b2 :: bs) with
       | Some (x, vs), Some (y, ws) => if String.eqb x y then Some (x, vs ++ ws) else None
       | _, _ => None end) in E.
    destruct (lm_item b) as [[y ws]|] eqn:E1; [|discriminate].
    destruct (lm (b2 :: bs)) as [[z us]|] eqn:E2; [|discriminate].
    destruct (String.eqb y z) eqn:Eyz; [|discriminate]. apply String.eqb_eq in Eyz. subst.
    inversion E; subst. cbn [any_P]. rewrite (lm_item_den b x ws E1), (IH x us eq_refl).
    split.
    + intros [[a [Ea [v [Hv ->]]]]|[a [Ea [v [Hv ->]]]]]; exists v; split; auto; exists v;
        split; auto; apply in_or_app; auto.
    + intros [a [Ea [v [Hv ->]]]]. apply in_app_or in Hv as [Hv|Hv]; [left|right]; exists v; eauto.
Qed.

Lemma litmem_den bs : scons_den (litmem bs) <-> any_P (all_P scons_den) bs.
Proof.
  unfold litmem. destruct (lm bs) as [[x vs]|] eqn:E.
  - rewrite (lm_den bs x vs E). simpl. tauto.
  - simpl. tauto.
Qed.

Lemma conj_den c : all_P scons_den (sc_conj c) <-> scons_den c.
Proof.
  destruct c as [| | |bs]; simpl; try tauto. destruct bs as [|b [|b2 bs]]; simpl; tauto.
Qed.

Lemma branches_den c : any_P (all_P scons_den) (sc_branches c) <-> scons_den c.
Proof. destruct c; simpl; tauto. Qed.

Lemma all_lits_spec (ts : list (sterm V Rust)) : forall vs, all_lits ts = Some vs -> ts = map SLit vs.
Proof.
  induction ts as [|t ts IH]; intros vs E; simpl in E.
  - inversion E. reflexivity.
  - destruct t; try discriminate. destruct (all_lits ts) as [ws|] eqn:Ew; [|discriminate].
    inversion E; subst. simpl. f_equal. apply IH. reflexivity.
Qed.

Lemma parse_den p : forall c, parse_pred p = NOk c -> (scons_den c <-> spred_den H h rho p).
Proof.
  induction p as [l op r|t ts|t lo hi inc|p IHp q IHq|p IHp q IHq]; intros c E; simpl in E.
  - destruct l; try discriminate. inversion E; subst. simpl. tauto.
  - destruct t as [x| |]; try discriminate. simpl.
    destruct ts as [|u ts'].
    + inversion E; subst. simpl. split.
      * intros [a [b [Ea [Eb Hne]]]]. exfalso. rewrite Ea in Eb. inversion Eb; subst. apply Hne. reflexivity.
      * intros [a [_ [u [[] _]]]].
    + destruct (all_lits (u :: ts')) as [vs|] eqn:El.
      * inversion E; subst. rewrite (all_lits_spec _ _ El). simpl. split.
        -- intros [a [Ea [v [Hv ->]]]]. exists v. split; auto. exists (SLit v). split; [apply in_map; auto|auto].
        -- intros [a [Ea [w [Hw Ew]]]]. apply in_map_iff in Hw as [v [<- Hv]]. simpl in Ew. inversion Ew; subst.
           exists a. split; auto. exists a. auto.
      * destruct ts' as [|u2 ts''].
        -- inversion E; subst. simpl. split.
           ++ intros [a [b [Ea [Eb ->]]]]. exists b. split; auto. exists u. auto.
           ++ intros [a [Ea [w [[<-|[]] Ew]]]]. exists a, a. auto.
        -- inversion E; subst. cbn [scons_den]. rewrite any_P_iff. split.
           ++ intros [b [Hb Hd]].
              assert (Hb' : In b (map (fun u => [SCCmp x CEq u]) (u :: u2 :: ts''))) by exact Hb.
              apply in_map_iff in Hb' as [w [<- Hw]]. simpl in Hd.
              destruct Hd as [[a [b' [Ea [Eb ->]]]] _]. exists b'. split; auto. exists w. auto.
           ++ intros [a [Ea [w [Hw Ew]]]]. exists [SCCmp x CEq w].
              split; [change (In [SCCmp x CEq w] (map (fun u => [SCCmp x CEq u]) (u :: u2 :: ts''))); apply (in_map (fun u => [SCCmp x CEq u])); auto|].
              simpl. split; auto. exists a, a. auto.
  - destruct t as [x| |]; try discriminate. destruct inc; inversion E; subst; simpl.
    + tauto.
    + split.
      * intros [HH1|[]]. destruct HH1 as [HA [HB _]].
        destruct HA as [a [l [Ea [El Hl]]]]. destruct HB as [a' [u [Ea' [Eu [Hu Hne]]]]].
        rewrite Ea in Ea'. inversion Ea'; subst. exists a', l, u. auto 7.
      * intros [a [l [u [Ea [El [Eu [Hl [Hu Hne]]]]]]]]. left. split; [exists a, l; auto|].
        split; auto. exists a, u. auto.
  - nb E. nb E. inversion E; subst. cbn [scons_den any_P all_P].
    rewrite compact_den, all_P_app, !conj_den, (IHp _ H0), (IHq _ H1). cbn [spred_den]. tauto.
  - nb E. nb E. inversion E; subst. rewrite litmem_den, any_P_app, !branches_den, (IHp _ H0), (IHq _ H1).
    cbn [spred_den]. tauto.
Qed.

End Parse.

Section ConsNames.
Context {V Rust : Type} (H : Host V Rust).

Fixpoint scons_names (c : scons V Rust) : list string :=
  match c with
  | SCCmp x _ r => x :: sterm_names H r
  | SCBetween x lo hi => x :: sterm_names H lo ++ sterm_names H hi
  | SCIn x _ => [x]
  | SCOr bs => flat_map (flat_map scons_names) bs
  end.

Section SconsInd.
Variable P : scons V Rust -> Prop.
Hypothesis HCmp : forall x op r, P (SCCmp x op r).
Hypothesis HBetween : forall x lo hi, P (SCBetween x lo hi).
Hypothesis HIn : forall x vs, P (SCIn x vs).
Hypothesis HOr : forall bs, Forall (Forall P) bs -> P (SCOr bs).

Fixpoint scons_ind' (c : scons V Rust) : P c :=
  match c with
  | SCCmp x op r => HCmp x op r
  | SCBetween x lo hi => HBetween x lo hi
  | SCIn x vs => HIn x vs
  | SCOr bs =>
      HOr bs
        ((fix outer (bs : list (list (scons V Rust))) : Forall (Forall P) bs :=
            match bs with
            | [] => Forall_nil _
            | b :: bs' =>
                Forall_cons b
                  ((fix inner (cs : list (scons V Rust)) : Forall P cs :=
                      match cs with
                      | [] => Forall_nil _
                      | c :: cs' => Forall_cons c (scons_ind' c) (inner cs')
                      end) b)
                  (outer bs')
            end) bs)
  end.
End SconsInd.

Lemma compact_names_n n : forall l : list (scons V Rust), List.length l <= n ->
  incl (flat_map scons_names (compact l)) (flat_map scons_names l).
Proof.
  induction n as [|n IH]; intros l Hl.
  - destruct l; simpl in *; [apply incl_refl|lia].
  - destruct l as [|c l]; [apply incl_refl|]. simpl in Hl.
    assert (Hnext : incl (flat_map scons_names (c :: compact l)) (flat_map scons_names (c :: l))).
    { simpl. apply incl_app; [apply incl_appl, incl_refl|apply incl_appr, IH; lia]. }
    rewrite compact_step.
    destruct c as [x op lo| | |]; try exact Hnext.
    destruct op; try exact Hnext.
    destruct l as [|d l]; try exact Hnext.
    destruct d as [y op' hi| | |]; try exact Hnext.
    destruct op'; try exact Hnext.
    destruct (String.eqb x y) eqn:Exy; [|exact Hnext].
    apply String.eqb_eq in Exy. subst. simpl in Hl. intros z Hz.
    assert (Hl' : In z (flat_map scons_names (compact l)) -> In z (flat_map scons_names l))
      by (apply IH; lia).
    simpl in Hz |- *. rewrite !in_app_iff in Hz. simpl. rewrite !in_app_iff. simpl. rewrite !in_app_iff.
    tauto.
Qed.

Lemma lm_names bs : forall x vs, lm bs = Some (x, vs) -> In x (flat_map (flat_map scons_names) bs).
Proof.
  induction bs as [|b bs IH]; intros x vs E; [discriminate|].
  assert (Hi : forall y ws, lm_item b = Some (y, ws) -> In y (flat_map scons_names b)).
  { intros y ws Eb. destruct b as [|c [|d b']]; simpl in Eb; try discriminate.
    - destruct c as [z op r| |z us|]; try discriminate.
      + destruct op; try discriminate. destruct r; try discriminate. inversion Eb; subst. simpl. auto.
      + inversion Eb; subst. simpl. auto.
    - destruct c as [z op r| | |]; try discriminate; destruct op, r; discriminate. }
  destruct bs as [|b2 bs].
  - simpl in E. simpl. rewrite app_nil_r. eapply Hi. exact E.
  - change (lm (b :: b2 :: bs)) with
      (match lm_item b, lm (b2 :: bs) with
       | Some (x, vs), Some (y, ws) => if String.eqb x y then Some (x, vs ++ ws) else None
       | _, _ => None end) in E.
    destruct (lm_item b) as [[y ws]|] eqn:E1; [|discriminate].
    destruct (lm (b2 :: bs)) as [[z us]|]; [|discriminate].
    destruct (String.eqb y z); [|discriminate]. inversion E; subst.
    simpl. apply in_or_app. left. apply (Hi x ws). reflexivity.
Qed.

Lemma conj_names c : incl (flat_map scons_names (sc_conj c)) (scons_names c).
Proof.
  destruct c as [| | |bs]; try inclt. destruct bs as [|b [|b2 bs]]; inclt.
Qed.

Lemma branches_names c : incl (flat_map (flat_map scons_names) (sc_branches c)) (scons_names c).
Proof. destruct c; first [inclt | apply incl_refl]. Qed.

Lemma parse_names p : forall c, parse_pred p = NOk c -> incl (scons_names c) (spred_names H p).
Proof.
  induction p as [l op r|t ts|t lo hi inc|p IHp q IHq|p IHp q IHq]; intros c E; simpl in E.
  - destruct l; try discriminate. inversion E; subst. simpl. apply incl_refl.
  - destruct t as [x| |]; try discriminate.
    assert (Hm : forall ts0, incl (flat_map (flat_map scons_names) (map (fun u => [SCCmp x CEq u]) ts0))
                                (x :: flat_map (sterm_names H) ts0)).
    { induction ts0 as [|w ts0 IHt]; simpl; [intros z []|]. intros z Hz. rewrite ?app_nil_r in Hz.
      destruct Hz as [<-|Hz]; [left; reflexivity|].
      apply in_app_or in Hz as [Hz|Hz]; [right; apply in_or_app; left; exact Hz|].
      apply IHt in Hz as [<-|Hz]; [left; reflexivity|right; apply in_or_app; right; exact Hz]. }
    destruct ts as [|u ts'].
    + inversion E; subst. simpl. intros z [<-|[<-|[]]]; left; reflexivity.
    + destruct (all_lits (u :: ts')) as [vs|].
      * inversion E; subst. intros z [<-|[]]. left. reflexivity.
      * destruct ts' as [|u2 ts''].
        -- inversion E; subst. inclt.
        -- inversion E; subst. intros z Hz. apply (Hm (u :: u2 :: ts'')). exact Hz.
  - destruct t as [x| |]; try discriminate. destruct inc; inversion E; subst; simpl.
    + apply incl_refl.
    + inclt.
  - nb E. nb E. inversion E; subst. intros z Hz. simpl in Hz. rewrite app_nil_r in Hz.
    apply (compact_names_n (List.length (sc_conj x ++ sc_conj x0))) in Hz; [|lia].
    rewrite flat_map_app in Hz. simpl. apply in_app_or in Hz as [Hz|Hz]; apply in_or_app.
    + left. apply (IHp _ H0). apply conj_names. exact Hz.
    + right. apply (IHq _ H1). apply conj_names. exact Hz.
  - nb E. nb E. inversion E; subst.
    assert (Hb : incl (flat_map (flat_map scons_names) (sc_branches x ++ sc_branches x0))
                      (spred_names H p ++ spred_names H q)).
    { rewrite flat_map_app. apply incl_app.
      - apply incl_appl. intros z Hz. apply (IHp _ H0). apply branches_names. exact Hz.
      - apply incl_appr. intros z Hz. apply (IHq _ H1). apply branches_names. exact Hz. }
    unfold litmem. destruct (lm _) as [[y vs]|] eqn:El.
    + intros z [<-|[]]. apply Hb. eapply lm_names. exact El.
    + exact Hb.
Qed.

End ConsNames.

(** ** The simulation *)

Section Sound.
Context {V Rust : Type} (H : Host V Rust) (rvar : string -> Rust) (to_bool : V -> option bool).
Hypothesis Hfvp : FreeVariablePreservation H.
Hypothesis Hrvar : forall x s, rust_value H (rvar x) s = s x.
Hypothesis Hrvar_fv : forall x, rust_fv H (rvar x) = [x].
Hypothesis Htest : forall e s, rust_test H e s = bind (rust_value H e s) to_bool.

Context (db : database V) (R K : list string) (hs hf : row V).
Hypothesis HKR : forall x, In x K -> In x R.
Hypothesis HH : forall x, In x R -> ~ In x K -> lookup hf x = lookup hs x.
Hypothesis H_ : ~ In "_"%string R.

Notation item := (CQ.item V Rust).
Notation sitem := (sitem V Rust).
Notation IDen := (CQ.item_den H db hf).
Notation SDen := (sitem_den H db hs).

(** Surface rows hold the scope [Bs], CQ_NF rows the scope [Bn]; they agree
    on surface names except the hoisted capture names [K], which the CQ_NF
    side never binds and reads from the host. *)
Record Rel (Bs Bn : list string) (rs rn : row V) : Prop := {
  r_dom_s : domeq rs Bs;
  r_dom_n : domeq rn Bn;
  r_eq : forall x, In x R -> ~ In x K -> lookup rn x = lookup rs x;
  r_K : forall x, In x K -> In x Bs -> lookup rs x = lookup hf x;
  r_Kn : forall x, In x K -> ~ In x Bn;
}.

Lemma rel_none_n Bs Bn rs rn x : Rel Bs Bn rs rn -> In x K -> lookup rn x = None.
Proof.
  intros Hr Hx. destruct (lookup rn x) eqn:E; auto. exfalso.
  apply (r_Kn _ _ _ _ Hr x Hx). apply (r_dom_n _ _ _ _ Hr). congruence.
Qed.

Lemma env_agree Bs Bn rs rn x : Rel Bs Bn rs rn -> In x R -> (In x K -> In x Bs) ->
  env hf rn x = env hs rs x.
Proof.
  intros Hr Hx Hv. unfold env. destruct (in_dec String.string_dec x K) as [Hk|Hk].
  - rewrite (rel_none_n _ _ _ _ _ Hr Hk). specialize (Hv Hk).
    assert (E := r_K _ _ _ _ Hr x Hk Hv).
    destruct (lookup rs x) eqn:Ers; [congruence|].
    exfalso. apply (r_dom_s _ _ _ _ Hr x); auto.
  - rewrite (r_eq _ _ _ _ Hr x Hx Hk). destruct (lookup rs x); auto.
Qed.

Lemma host_agree Bs Bn rs rn x : Rel Bs Bn rs rn -> In x R ->
  (In x K -> In x Bs) -> (~ In x K -> ~ In x Bs) -> lookup hf x = env hs rs x.
Proof.
  intros Hr Hx Hv Hc. unfold env. destruct (in_dec String.string_dec x K) as [Hk|Hk].
  - specialize (Hv Hk). rewrite (r_K _ _ _ _ Hr x Hk Hv).
    destruct (lookup hf x) eqn:E; auto.
    exfalso. apply (r_dom_s _ _ _ _ Hr x); auto. rewrite (r_K _ _ _ _ Hr x Hk Hv). exact E.
  - specialize (Hc Hk). destruct (lookup rs x) eqn:E.
    + exfalso. apply Hc. apply (r_dom_s _ _ _ _ Hr). congruence.
    + apply HH; auto.
Qed.

Lemma valid_agree Bs Bn rs rn e : Rel Bs Bn rs rn -> incl (rust_fv H e) R ->
  validb Bs K (rust_fv H e) = true -> agree_on (rust_fv H e) (env hf rn) (env hs rs).
Proof.
  intros Hr Hi Hv x Hx. rewrite validb_spec in Hv. apply (env_agree Bs Bn); auto.
Qed.

Lemma host_agree_e Bs Bn rs rn e : Rel Bs Bn rs rn -> incl (rust_fv H e) R ->
  hostb Bs K (rust_fv H e) = true -> agree_on (rust_fv H e) (lookup hf) (env hs rs).
Proof.
  intros Hr Hi Hv x Hx. rewrite hostb_spec in Hv. destruct (Hv x Hx).
  apply (host_agree Bs Bn rs rn); auto.
Qed.

Lemma value_agree e s1 s2 : agree_on (rust_fv H e) s1 s2 -> rust_value H e s1 = rust_value H e s2.
Proof. intros A. apply (Hfvp e s1 s2 A). Qed.

Lemma test_agree e s1 s2 : agree_on (rust_fv H e) s1 s2 -> rust_test H e s1 = rust_test H e s2.
Proof. intros A. apply (Hfvp e s1 s2 A). Qed.

Lemma iter_agree e s1 s2 : agree_on (rust_fv H e) s1 s2 -> rust_iter H e s1 = rust_iter H e s2.
Proof. intros A. apply (Hfvp e s1 s2 A). Qed.

(** A step that keeps both rows. *)
Lemma rel_app_nil Bs Bn rs rn : Rel Bs Bn rs rn -> Rel (Bs ++ []) (Bn ++ []) rs rn.
Proof. rewrite !app_nil_r. auto. Qed.

Definition sim (i : sitem) (out : list item) (Bs Bn : list string) : Prop :=
  forall rs0 rn0, Rel Bs Bn rs0 rn0 ->
    (forall rs, SDen i rs0 rs ->
       exists rn, CQ.kleisli IDen out rn0 rn /\ Rel (Bs ++ sbinders i) (Bn ++ binders_out out) rs rn) /\
    (forall rn, CQ.kleisli IDen out rn0 rn ->
       exists rs, SDen i rs0 rs /\ Rel (Bs ++ sbinders i) (Bn ++ binders_out out) rs rn).

Definition bsim (b : list sitem) (out : list item) (Bs Bn : list string) : Prop :=
  forall rs0 rn0, Rel Bs Bn rs0 rn0 ->
    (forall rs, kl SDen b rs0 rs ->
       exists rn, CQ.kleisli IDen out rn0 rn /\ Rel (Bs ++ flat_map sbinders b) (Bn ++ binders_out out) rs rn) /\
    (forall rn, CQ.kleisli IDen out rn0 rn ->
       exists rs, kl SDen b rs0 rs /\ Rel (Bs ++ flat_map sbinders b) (Bn ++ binders_out out) rs rn).

Lemma kleisli_one (F : item -> row V -> row V -> Prop) i rho r : CQ.kleisli F [i] rho r <-> F i rho r.
Proof. simpl. split; [intros [r' [Hi ->]]; exact Hi|intros Hi; exists r; auto]. Qed.

Lemma binders_out_one (i : item) : binders_out [i] = CQ.item_binders i.
Proof. unfold binders_out. simpl. apply app_nil_r. Qed.

(** *** Scope resolution *)

Lemma res_name_ok Bs Bn rs rn x t : Rel Bs Bn rs rn -> In x R ->
  res_name rvar Bs K x = NOk t -> term_value H hf rn t = env hs rs x.
Proof.
  intros Hr Hx E. unfold res_name in E.
  destruct (mem x K) eqn:Ek; [destruct (mem x Bs) eqn:Eb; [|discriminate]|destruct (mem x Bs) eqn:Eb];
    inversion E; subst; simpl.
  - apply mem_In in Ek. apply mem_In in Eb. rewrite Hrvar.
    apply (host_agree Bs Bn rs rn); auto; intros C; contradiction.
  - apply mem_false in Ek. apply mem_In in Eb. rewrite (r_eq _ _ _ _ Hr x Hx Ek). unfold env.
    destruct (lookup rs x) eqn:E1; auto. exfalso. apply (r_dom_s _ _ _ _ Hr x); auto.
  - apply mem_false in Ek. apply mem_false in Eb. rewrite Hrvar.
    apply (host_agree Bs Bn rs rn); auto; intros C; contradiction.
Qed.

Lemma res_left_ok Bs Bn rs rn x t : Rel Bs Bn rs rn -> In x R ->
  res_left rvar Bs K x = NOk t -> term_value H hf rn t = env hs rs x.
Proof.
  intros Hr Hx E. unfold res_left in E. destruct (mem x K || mem x Bs); [|discriminate].
  apply (res_name_ok Bs Bn); auto.
Qed.

Lemma res_term_ok Bs Bn rs rn st t : Rel Bs Bn rs rn -> incl (sterm_names H st) R ->
  res_term H rvar Bs K st = NOk t -> term_value H hf rn t = sterm_value H hs rs st.
Proof.
  intros Hr Hi E. destruct st as [x|v|e]; simpl in E.
  - apply (res_name_ok Bs Bn rs rn); auto. apply Hi. left. reflexivity.
  - inversion E. reflexivity.
  - destruct (hostb Bs K (rust_fv H e)) eqn:Eh; [|discriminate]. inversion E; subst. simpl.
    apply value_agree. apply (host_agree_e Bs Bn rs rn); auto.
Qed.

Lemma res_cons_ok Bs Bn rs rn (c : scons V Rust) : Rel Bs Bn rs rn ->
  forall c', incl (scons_names H c) R -> res_cons H rvar Bs K c = NOk c' ->
  (scons_den H hs rs c <-> constraint_den H hf rn c').
Proof.
  intros Hr. induction c as [x op r|x lo hi|x vs|bs IH] using scons_ind'; intros c' Hi E; simpl in *.
  - nb E. nb E. inversion E; subst. cbn [constraint_den].
    rewrite (res_left_ok Bs Bn rs rn x _ Hr (Hi x (or_introl eq_refl)) H0).
    rewrite (res_term_ok Bs Bn rs rn r _ Hr (fun z Hz => Hi z (or_intror Hz)) H1). tauto.
  - nb E. nb E. nb E. inversion E; subst. cbn [constraint_den].
    rewrite (res_left_ok Bs Bn rs rn x _ Hr (Hi x (or_introl eq_refl)) H0).
    rewrite (res_term_ok Bs Bn rs rn lo _ Hr (fun z Hz => Hi z (or_intror (in_or_app _ _ _ (or_introl Hz)))) H1).
    rewrite (res_term_ok Bs Bn rs rn hi _ Hr (fun z Hz => Hi z (or_intror (in_or_app _ _ _ (or_intror Hz)))) H2).
    tauto.
  - nb E. inversion E; subst. cbn [constraint_den]. rewrite (res_left_ok Bs Bn rs rn x _ Hr (Hi x (or_introl eq_refl)) H0). tauto.
  - nb E. inversion E; subst. clear E. cbn [constraint_den]. rename x into bs'. revert bs' Hi H0.
    induction bs as [|b bs IHb]; intros bs' Hi E; simpl in E.
    + inversion E; subst. simpl. tauto.
    + nb E. nb E. inversion E; subst. inversion IH as [|? ? IHb1 IHbs]; subst.
      cbn [any_P]. rewrite (IHb IHbs x0) by (auto; intros z Hz; apply Hi; simpl; apply in_or_app; auto).
      apply or_iff_compat_r. clear IHb IHbs E IH. revert x H0.
      assert (Hb : incl (flat_map (scons_names H) b) R) by (intros z Hz; apply Hi; simpl; apply in_or_app; auto).
      clear Hi. induction b as [|c b IHc]; intros cs E; simpl in E.
      * inversion E; subst. simpl. tauto.
      * nb E. nb E. inversion E; subst. inversion IHb1 as [|? ? Hc Hbs]; subst. cbn [all_P].
        rewrite (Hc _ (fun z Hz => Hb z (in_or_app _ _ _ (or_introl Hz))) H0).
        rewrite (IHc Hbs (fun z Hz => Hb z (in_or_app _ _ _ (or_intror Hz))) _ H2). tauto.
Qed.

(** *** [append_resolved] and the orientation of comparisons *)

Lemma cmp_flip c a b : cmp_den H (flipc c) b a <-> cmp_den H c a b.
Proof.
  destruct c; simpl; split; intros Hc.
  all: first [ symmetry; exact Hc | exact Hc | (intros E; apply Hc; symmetry; exact E)
             | (destruct Hc as [A B]; split; [exact A|intros E; apply B; symmetry; exact E]) ].
Qed.

Lemma canon_den top h rho c : constraint_den H h rho (canon top c) <-> constraint_den H h rho c.
Proof.
  induction c as [l op r|t lo hi|t lits|bs IH] using constraint_ind'; simpl; try tauto.
  - destruct (top_var top l); [tauto|]. destruct (top_var top r); [|tauto]. simpl.
    split; intros [a [b [Ea [Eb Hc]]]]; exists b, a; repeat split; auto; apply cmp_flip; auto.
  - induction bs as [|b bs IHb]; simpl; [tauto|]. inversion IH as [|? ? Hb Hbs]; subst.
    rewrite (IHb Hbs). apply or_iff_compat_r. clear IHb Hbs IH. induction b as [|c b IHc]; simpl; [tauto|].
    inversion Hb as [|? ? Hc Hb']; subst. rewrite Hc, (IHc Hb'). tauto.
Qed.

Lemma to_items_den top c : forall rho r,
  CQ.kleisli IDen (to_items top c) rho r <-> r = rho /\ constraint_den H hf rho c.
Proof.
  induction c as [l op r|t lo hi|t lits|bs IH] using constraint_ind'; intros rho r0;
  assert (Hw : forall c', CQ.kleisli IDen [CQ.Where (canon top c')] rho r0 <-> r0 = rho /\ constraint_den H hf rho c')
    by (intros c'; rewrite kleisli_one; cbn [CQ.item_den]; rewrite canon_den; tauto).
  - destruct l as [x|v|e]; try exact (Hw _). destruct op; try exact (Hw _).
    destruct r as [y|w|f]; try exact (Hw _).
    + cbn [to_items]. rewrite kleisli_one. cbn [CQ.item_den constraint_den term_value]. unfold equality_den. simpl. split.
      * intros [-> [a [Ea Eb]]]. split; auto. exists a, a. auto.
      * intros [-> [a [b [Ea [Eb Hab]]]]]. split; auto. exists a. split; [exact Ea|]. simpl in *. congruence.
    + cbn [to_items]. rewrite kleisli_one. cbn [CQ.item_den constraint_den term_value]. unfold equality_den. simpl. split.
      * intros [-> [a [Ea Eb]]]. inversion Eb; subst. split; auto. exists a, a. auto.
      * intros [-> [a [b [Ea [Eb Hab]]]]]. split; auto. exists a. split; [exact Ea|]. simpl in *. congruence.
  - exact (Hw _).
  - exact (Hw _).
  - destruct bs as [|b [|b2 bs]]; try exact (Hw _).
    inversion IH as [|? ? Hb _]; subst. cbn [to_items constraint_den any_P].
    clear IH Hw. revert rho r0. induction b as [|c b IHc]; intros rho r0; simpl.
    + split; [intros ->; tauto|intros [-> _]; reflexivity].
    + inversion Hb as [|? ? Hc Hb']; subst. rewrite kleisli_app. split.
      * intros [m [Hm Hr]]. apply Hc in Hm as [-> Hcc]. apply (IHc Hb') in Hr as [-> Hcs].
        split; auto. destruct Hcs as [Hcs|[]]. left. split; auto.
      * intros [-> [[Hcc Hcs]|[]]]. exists rho. split; [apply Hc; auto|]. apply (IHc Hb'). split; auto.
Qed.

Lemma to_items_binders top (c : constraint V Rust) : binders_out (to_items top c) = [].
Proof.
  induction c as [l op r|t lo hi|t lits|bs IH] using constraint_ind'.
  - destruct l; [destruct op; [destruct r| | | | |]| |]; reflexivity.
  - reflexivity.
  - reflexivity.
  - destruct bs as [|b [|b2 bs]]; try reflexivity. inversion IH as [|? ? Hb _]; subst.
    cbn [to_items]. clear IH. induction b as [|c b IHc]; [reflexivity|]. inversion Hb; subst.
    rewrite binders_out_app. rewrite H2, IHc; auto.
Qed.

(** *** One-step cases *)

Lemma sim_cond i out Bs Bn (P : row V -> row V -> Prop) :
  sbinders i = [] -> binders_out out = [] ->
  (forall rs0 rn0, Rel Bs Bn rs0 rn0 ->
     (forall rs, SDen i rs0 rs <-> rs = rs0 /\ P rs0 rn0) /\
     (forall rn, CQ.kleisli IDen out rn0 rn <-> rn = rn0 /\ P rs0 rn0)) ->
  sim i out Bs Bn.
Proof.
  intros Bi Bo Hk rs0 rn0 Hr. rewrite Bi, Bo. destruct (Hk rs0 rn0 Hr) as [Hs Hn]. split.
  - intros rs Hd. apply Hs in Hd as [-> HP]. exists rn0. split; [apply Hn; auto|apply rel_app_nil; auto].
  - intros rn Hd. apply Hn in Hd as [-> HP]. exists rs0. split; [apply Hs; auto|apply rel_app_nil; auto].
Qed.

Lemma sim_where p c c' top Bs Bn : incl (spred_names H p) R ->
  parse_pred p = NOk c -> res_cons H rvar Bs K c = NOk c' -> sim (SWhere p) (to_items top c') Bs Bn.
Proof.
  intros Hi Ep Er. apply (sim_cond _ _ _ _ (fun rs0 rn0 => constraint_den H hf rn0 c')); auto.
  - apply to_items_binders.
  - intros rs0 rn0 Hr. split.
    + intros rs. simpl. rewrite <- (res_cons_ok Bs Bn rs0 rn0 c Hr c' (fun z Hz => Hi z (parse_names H p c Ep z Hz)) Er).
      rewrite (parse_den H hs rs0 p c Ep). tauto.
    + intros rn. apply to_items_den.
Qed.

Lemma neg_args_ok Bs Bn rs rn args nargs : Rel Bs Bn rs rn ->
  incl (flat_map (sarg_names H) args) R -> nmap (neg_arg rvar Bs K) args = NOk nargs ->
  forall t, sneg_den H hs rs args t <-> CQ.neg_den H hf nargs rn t.
Proof.
  intros Hr. revert nargs. induction args as [|a args IH]; intros nargs Hi E t; simpl in E.
  - inversion E; subst. destruct t; simpl; tauto.
  - nb E. nb E. inversion E; subst.
    assert (Hi' : incl (flat_map (sarg_names H) args) R) by (intros z Hz; apply Hi; simpl; apply in_or_app; auto).
    destruct t as [|v t]; [destruct a, x; simpl; tauto|].
    destruct a as [y| |c|e]; simpl in H0.
    + nb H0. inversion H0; subst. simpl. rewrite (IH _ Hi' H1 t).
      rewrite (res_name_ok Bs Bn rs rn y _ Hr (Hi y (or_introl eq_refl)) H2). tauto.
    + inversion H0; subst. simpl. apply IH; auto.
    + inversion H0; subst. simpl. rewrite (IH _ Hi' H1 t). split; intros [A B]; split; congruence.
    + discriminate.
Qed.

Lemma sim_neg rel args nargs Bs Bn : incl (flat_map (sarg_names H) args) R ->
  nmap (neg_arg rvar Bs K) args = NOk nargs -> sim (SNeg rel args) [CQ.Negation rel nargs] Bs Bn.
Proof.
  intros Hi E. apply (sim_cond _ _ _ _ (fun rs0 rn0 => exists ts, assoc db rel = Some ts /\
      ~ (exists t, In t ts /\ CQ.neg_den H hf nargs rn0 t))); auto.
  intros rs0 rn0 Hr. split.
  - intros rs. simpl. split.
    + intros [ts [Ets [-> Hn]]]. split; auto. exists ts. split; auto. intros [t [Ht Hd]].
      apply Hn. exists t. split; auto. apply (neg_args_ok Bs Bn rs0 rn0 args nargs Hr Hi E). exact Hd.
    + intros [-> [ts [Ets Hn]]]. exists ts. split; auto. split; auto. intros [t [Ht Hd]].
      apply Hn. exists t. split; auto. apply (neg_args_ok Bs Bn rs0 rn0 args nargs Hr Hi E). exact Hd.
  - intros rn. rewrite kleisli_one. simpl. split.
    + intros [ts [Ets [-> Hn]]]. split; auto. exists ts. auto.
    + intros [-> [ts [Ets Hn]]]. exists ts. auto.
Qed.

Lemma sim_if e Bs Bn : incl (rust_fv H e) R -> validb Bs K (rust_fv H e) = true ->
  sim (SIf e) [CQ.Filter e] Bs Bn.
Proof.
  intros Hi Hv. apply (sim_cond _ _ _ _ (fun rs0 rn0 => rust_test H e (env hf rn0) = Some true)); auto.
  intros rs0 rn0 Hr. split.
  - intros rs. simpl. rewrite (test_agree e _ _ (valid_agree Bs Bn rs0 rn0 e Hr Hi Hv)). tauto.
  - intros rn. rewrite kleisli_one. simpl. tauto.
Qed.

Lemma sim_if_cap e c Bs Bn : incl (rust_fv H e) R -> hostb Bs K (rust_fv H e) = true ->
  ~ In c Bn -> capsem H hf c e -> sim (SIf e) [CQ.Filter (rvar c)] Bs Bn.
Proof.
  intros Hi Hv Hc [v [Ec Ev]].
  apply (sim_cond _ _ _ _ (fun _ _ => to_bool v = Some true)); auto.
  intros rs0 rn0 Hr. split.
  - intros rs. simpl. rewrite Htest.
    rewrite <- (value_agree e _ _ (host_agree_e Bs Bn rs0 rn0 e Hr Hi Hv)), Ev. simpl. tauto.
  - intros rn. rewrite kleisli_one. simpl. rewrite Htest, Hrvar. unfold env.
    assert (En : lookup rn0 c = None).
    { destruct (lookup rn0 c) eqn:E; auto. exfalso. apply Hc. apply (r_dom_n _ _ _ _ Hr). congruence. }
    rewrite En, Ec. simpl. tauto.
Qed.

Lemma rel_bind Bs Bn rs rn x v : Rel Bs Bn rs rn -> ~ In (binder_name x) K ->
  Rel (Bs ++ opt_names x) (Bn ++ [binder_name x]) (sbind_opt x rs v) (update rn (binder_name x) v).
Proof.
  intros Hr Hx. destruct Hr as [Ds Dn Eq Kk Kn]. constructor.
  - intros y. destruct x as [x|]; cbn [sbind_opt opt_names].
    + rewrite in_app_iff, NF.lookup_update. simpl. destruct (String.eqb y x) eqn:E.
      * apply String.eqb_eq in E. subst. split; [discriminate|auto].
      * apply String.eqb_neq in E. rewrite <- (Ds y). split; [intros [A|[A|[]]]; [auto|congruence]|auto].
    + rewrite app_nil_r. apply Ds.
  - intros y. rewrite in_app_iff, NF.lookup_update. simpl. destruct (String.eqb y (binder_name x)) eqn:E.
    + apply String.eqb_eq in E. subst. split; [discriminate|auto].
    + apply String.eqb_neq in E. rewrite <- (Dn y). split; [intros [A|[A|[]]]; [auto|congruence]|auto].
  - intros y Hy Hk. rewrite NF.lookup_update. destruct x as [x|]; cbn [sbind_opt opt_names binder_name].
    + rewrite NF.lookup_update. destruct (String.eqb y x); auto.
    + destruct (String.eqb y "_") eqn:E; [apply String.eqb_eq in E; subst; contradiction|auto].
  - intros y Hk Hy. rewrite in_app_iff in Hy. destruct x as [x|]; cbn [sbind_opt opt_names binder_name In] in *.
    + rewrite NF.lookup_update. destruct (String.eqb y x) eqn:E.
      * apply String.eqb_eq in E. subst. contradiction.
      * destruct Hy as [Hy|[Hy|[]]]; [auto|subst; rewrite String.eqb_refl in E; discriminate].
    + destruct Hy as [Hy|[]]. auto.
  - intros y Hk Hy. rewrite in_app_iff in Hy. destruct Hy as [Hy|[Hy|[]]]; [apply (Kn y Hk Hy)|subst; auto].
Qed.

Lemma sbinders_let x (e : Rust) : sbinders (SLet (V:=V) x e) = opt_names x.
Proof. destruct x; reflexivity. Qed.

Lemma sbinders_for x (e : Rust) : sbinders (SFor (V:=V) x e) = opt_names x.
Proof. destruct x; reflexivity. Qed.

Lemma sim_let_with x e f Bs Bn : ~ In (binder_name x) K ->
  (forall rs0 rn0, Rel Bs Bn rs0 rn0 -> rust_value H f (env hf rn0) = rust_value H e (env hs rs0)) ->
  sim (SLet x e) [CQ.Let (binder_name x) f] Bs Bn.
Proof.
  intros Hx Hv rs0 rn0 Hr. rewrite sbinders_let, binders_out_one. cbn [CQ.item_binders]. split.
  - intros rs [v [Ev ->]]. exists (update rn0 (binder_name x) v). split.
    + apply kleisli_one. cbn [CQ.item_den]. exists v. rewrite (Hv rs0 rn0 Hr). auto.
    + apply rel_bind; auto.
  - intros rn Hn. apply kleisli_one in Hn. cbn [CQ.item_den] in Hn. destruct Hn as [v [Ev ->]]. exists (sbind_opt x rs0 v). split.
    + exists v. rewrite <- (Hv rs0 rn0 Hr). auto.
    + apply rel_bind; auto.
Qed.

Lemma sim_let x e Bs Bn : incl (rust_fv H e) R -> validb Bs K (rust_fv H e) = true ->
  ~ In (binder_name x) K -> sim (SLet x e) [CQ.Let (binder_name x) e] Bs Bn.
Proof.
  intros Hi Hv Hx. apply sim_let_with; auto. intros rs0 rn0 Hr.
  apply value_agree. apply (valid_agree Bs Bn); auto.
Qed.

Lemma sim_let_cap x e c Bs Bn : incl (rust_fv H e) R -> hostb Bs K (rust_fv H e) = true ->
  ~ In (binder_name x) K -> ~ In c Bn -> capsem H hf c e -> sim (SLet x e) [CQ.Let (binder_name x) (rvar c)] Bs Bn.
Proof.
  intros Hi Hv Hx Hc [v [Ec Ev]]. apply sim_let_with; auto. intros rs0 rn0 Hr.
  rewrite Hrvar.
  assert (En : env hf rn0 c = lookup hf c).
  { unfold env. destruct (lookup rn0 c) eqn:E; auto. exfalso. apply Hc. apply (r_dom_n _ _ _ _ Hr). congruence. }
  rewrite En, Ec, <- Ev. apply value_agree. apply (host_agree_e Bs Bn rs0 rn0); auto.
Qed.

Lemma sim_for x e Bs Bn : incl (rust_fv H e) R -> validb Bs K (rust_fv H e) = true ->
  ~ In (binder_name x) K -> sim (SFor x e) [CQ.For (binder_name x) e] Bs Bn.
Proof.
  intros Hi Hv Hx rs0 rn0 Hr. rewrite sbinders_for, binders_out_one. cbn [CQ.item_binders].
  assert (Ei : rust_iter H e (env hf rn0) = rust_iter H e (env hs rs0))
    by (apply iter_agree; apply (valid_agree Bs Bn); auto).
  split.
  - intros rs [vs [v [Evs [Hin ->]]]]. exists (update rn0 (binder_name x) v). split.
    + apply kleisli_one. cbn [CQ.item_den]. exists vs, v. rewrite Ei. auto.
    + apply rel_bind; auto.
  - intros rn Hn. apply kleisli_one in Hn. cbn [CQ.item_den] in Hn. destruct Hn as [vs [v [Evs [Hin ->]]]].
    exists (sbind_opt x rs0 v). split.
    + exists vs, v. rewrite <- Ei. auto.
    + apply rel_bind; auto.
Qed.

(** *** Atoms *)

Implicit Types ps : list (apos V Rust).

Definition pos_refs (p : apos V Rust) : list string :=
  match p with PRep x k => [x; k] | PClosed k _ | PLoc k _ _ => [k] | _ => [] end.
Definition pos_fv (p : apos V Rust) : list string :=
  match p with PClosed _ e | PLoc _ _ e => rust_fv H e | _ => [] end.
Definition pos_loc (p : apos V Rust) : list string :=
  match p with PLoc _ v _ => [v] | _ => [] end.

Lemma scan_src N clause pos logical local seen args : forall ps N',
  scan H N clause pos logical local seen args = NOk (ps, N') -> map pos_src ps = args.
Proof.
  revert N pos seen. induction args as [|a args IH]; intros N pos seen ps N' E; simpl in E.
  - inversion E. reflexivity.
  - destruct a as [x| |c|e].
    + destruct (mem x seen).
      * nbn E k Hk. nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst. simpl. f_equal. eapply IH. exact Hr.
      * nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst. simpl. f_equal. eapply IH. exact Hr.
    + nbn E k Hk. nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst. simpl. f_equal. eapply IH. exact Hr.
    + nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst. simpl. f_equal. eapply IH. exact Hr.
    + nbn E k Hk. destruct (disjointb (rust_fv H e) logical).
      * nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst. simpl. f_equal. eapply IH. exact Hr.
      * destruct (disjointb (rust_fv H e) local).
        -- nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst. simpl. f_equal. eapply IH. exact Hr.
        -- nbn E w Hw. nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst. simpl. f_equal. eapply IH. exact Hr.
Qed.

Lemma scan_first N clause pos logical local seen args : forall ps N' t y,
  scan H N clause pos logical local seen args = NOk (ps, N') ->
  ~ In y seen -> ~ In y (flat_map pos_gen ps) ->
  sfirst (map pos_src ps) t y = cfirst (map pos_arg ps) t y.
Proof.
  revert N pos seen. induction args as [|a args IH]; intros N pos seen ps N' t y E Hs Hg; simpl in E.
  - inversion E; subst. destruct t; reflexivity.
  - assert (Hk : forall k, In k (flat_map pos_gen ps) -> String.eqb k y = false)
      by (intros k Hk'; apply String.eqb_neq; intros <-; contradiction).
    destruct a as [x| |c|e].
    + destruct (mem x seen) eqn:Ex.
      * nbn E k Hkk. nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst.
        assert (Hyx : String.eqb x y = false) by (apply String.eqb_neq; intros <-; apply mem_In in Ex; contradiction).
        destruct t as [|v t]; [reflexivity|]. simpl.
        rewrite Hyx, (Hk (fst k)) by (left; reflexivity). eapply IH; eauto.
        intros C. apply Hg. simpl. right. exact C.
      * nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst.
        destruct t as [|v t]; [reflexivity|]. simpl.
        destruct (String.eqb x y) eqn:Exy; auto.
        eapply IH; eauto. intros [C|C]; [apply String.eqb_neq in Exy; auto|auto].
    + nbn E k Hkk. nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst.
      destruct t as [|v t]; [reflexivity|]. simpl.
      rewrite (Hk (fst k)) by (left; reflexivity). eapply IH; eauto.
      * intros [C|C]; [subst; apply Hg; left; reflexivity|auto].
      * intros C. apply Hg. right. exact C.
    + nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst.
      destruct t as [|v t]; [reflexivity|]. simpl. eapply IH; eauto.
    + nbn E k Hkk. destruct (disjointb (rust_fv H e) logical).
      * nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst.
        destruct t as [|v t]; [reflexivity|]. simpl.
        rewrite (Hk (fst k)) by (left; reflexivity). eapply IH; eauto.
        -- intros [C|C]; [subst; apply Hg; left; reflexivity|auto].
        -- intros C. apply Hg. right. exact C.
      * destruct (disjointb (rust_fv H e) local).
        -- nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst.
           destruct t as [|v t]; [reflexivity|]. simpl.
           rewrite (Hk (fst k)) by (left; reflexivity). eapply IH; eauto.
           ++ intros [C|C]; [subst; apply Hg; left; reflexivity|auto].
           ++ intros C. apply Hg. right. right. exact C.
        -- nbn E w Hw. nbn E rr Hr. destruct rr as [ps1 N1]. inversion E; subst.
           destruct t as [|v t]; [reflexivity|]. simpl.
           rewrite (Hk (fst k)) by (left; reflexivity). eapply IH; eauto.
           ++ intros [C|C]; [subst; apply Hg; left; reflexivity|auto].
           ++ intros C. apply Hg. right. right. exact C.
Qed.

Definition post_ok (ps : list (apos V Rust)) (r : row V) : Prop :=
  all_P (fun p => match p with
                  | PRep x k => exists a, lookup r x = Some a /\ lookup r k = Some a
                  | PClosed k e => exists a b, lookup r k = Some a /\ rust_value H e (lookup hf) = Some b /\ a = b
                  | PLoc k _ e => exists w, rust_value H e (env hf r) = Some w /\ lookup r k = Some w
                  | _ => True
                  end) ps.

Lemma post_ok_ext ps r r' : (forall y, In y (flat_map pos_refs ps ++ flat_map pos_fv ps) -> lookup r y = lookup r' y) ->
  (post_ok ps r <-> post_ok ps r').
Proof.
  induction ps as [|p ps IH]; intros Ha; unfold post_ok in *; cbn [all_P]; [tauto|].
  rewrite IH by (intros y Hy; apply Ha; rewrite !in_app_iff in *; simpl; rewrite !in_app_iff; tauto).
  apply and_iff_compat_r.
  assert (Hp : forall y, In y (pos_refs p) -> lookup r y = lookup r' y)
    by (intros y Hy; apply Ha; simpl; rewrite !in_app_iff; tauto).
  assert (He : forall y, In y (pos_fv p) -> env hf r y = env hf r' y)
    by (intros y Hy; unfold env; rewrite (Ha y); [reflexivity|simpl; rewrite !in_app_iff; tauto]).
  destruct p as [x|x k|c|k|k e|k v e]; simpl in *; try tauto.
  - rewrite (Hp x), (Hp k) by auto. tauto.
  - rewrite (Hp k) by auto. tauto.
  - rewrite (Hp k) by auto. rewrite (value_agree e (env hf r) (env hf r') He). tauto.
Qed.

Lemma binders_post ps : binders_out (flat_map pos_post ps) = flat_map pos_loc ps.
Proof.
  induction ps as [|p ps IH]; [reflexivity|]. simpl. rewrite binders_out_app, IH.
  destruct p; reflexivity.
Qed.

Lemma post_sem ps : forall r1,
  NoDup (flat_map pos_loc ps) -> (forall v, In v (flat_map pos_loc ps) -> lookup r1 v = None) ->
  (forall v, In v (flat_map pos_loc ps) -> ~ In v (flat_map pos_refs ps ++ flat_map pos_fv ps)) ->
  (forall r, CQ.kleisli IDen (flat_map pos_post ps) r1 r ->
     post_ok ps r1 /\ (forall y, ~ In y (flat_map pos_loc ps) -> lookup r y = lookup r1 y) /\
     (forall v, In v (flat_map pos_loc ps) -> lookup r v <> None)) /\
  (post_ok ps r1 -> exists r, CQ.kleisli IDen (flat_map pos_post ps) r1 r /\
     (forall y, ~ In y (flat_map pos_loc ps) -> lookup r y = lookup r1 y) /\
     (forall v, In v (flat_map pos_loc ps) -> lookup r v <> None)).
Proof.
  induction ps as [|p ps IH]; intros r1 Nd Hn Hd.
  - simpl. split.
    + intros r ->. split; [exact I|split; auto; intros v []].
    + intros _. exists r1. split; [reflexivity|]. split; [auto|intros v []].
  - assert (Nd' : NoDup (flat_map pos_loc ps)) by (simpl in Nd; apply NoDup_app_remove_l in Nd; exact Nd).
    assert (Hd' : forall v, In v (flat_map pos_loc ps) -> ~ In v (flat_map pos_refs ps ++ flat_map pos_fv ps)).
    { intros v Hv C. apply (Hd v); [simpl; apply in_or_app; auto|]. simpl. rewrite !in_app_iff in *. tauto. }
    destruct p as [x|x k|c|k|k e|k v e]; cbn [flat_map pos_post pos_loc app] in *;
      try (unfold post_ok; cbn [all_P]; fold (post_ok ps r1); destruct (IH r1 Nd' Hn Hd') as [IHf IHb];
           split; [intros r Hr; destruct (IHf r Hr) as [A B]; split; [split; [exact I|exact A]|exact B]
                  |intros [_ Hp]; exact (IHb Hp)]; fail).
    + (* PRep *)
      unfold post_ok. cbn [all_P]. fold (post_ok ps r1). destruct (IH r1 Nd' Hn Hd') as [IHf IHb]. split.
      * intros r Hr. cbn [CQ.kleisli CQ.item_den] in Hr. destruct Hr as [r' [[-> Heq] Hr]].
        destruct (IHf r Hr) as [A B]. split; [split; auto|exact B].
      * intros [Heq Hp]. destruct (IHb Hp) as [r [Hr B]]. exists r. split; auto.
        cbn [CQ.kleisli CQ.item_den]. exists r1. split; auto.
    + (* PClosed *)
      unfold post_ok. cbn [all_P]. fold (post_ok ps r1). destruct (IH r1 Nd' Hn Hd') as [IHf IHb]. split.
      * intros r Hr. cbn [CQ.kleisli CQ.item_den] in Hr. destruct Hr as [r' [[-> Hc] Hr]].
        destruct (IHf r Hr) as [A B]. split; [split; auto|exact B].
      * intros [Hc Hp]. destruct (IHb Hp) as [r [Hr B]]. exists r. split; auto.
        cbn [CQ.kleisli CQ.item_den]. exists r1. auto.
    + (* PLoc *)
      inversion Nd as [|? ? Nv Nd2]; subst.
      assert (Hvk : v <> k) by (intros ->; apply (Hd k (or_introl eq_refl)); simpl; auto).
      assert (Hvfv : ~ In v (rust_fv H e)) by (intros C; apply (Hd v (or_introl eq_refl)); simpl; rewrite !in_app_iff; tauto).
      assert (Hvrest : ~ In v (flat_map pos_refs ps ++ flat_map pos_fv ps))
        by (intros C; apply (Hd v (or_introl eq_refl)); simpl; rewrite !in_app_iff in *; tauto).
      unfold post_ok. cbn [all_P]. fold (post_ok ps r1).
      split.
      * intros r Hr. cbn [CQ.kleisli] in Hr. destruct Hr as [r' [Hl [r'' [Hi Hr]]]].
        cbn [CQ.item_den] in Hl, Hi. destruct Hl as [w [Ew ->]].
        destruct Hi as [-> [a [Ek Ev]]]. cbn [eq_left eq_right eq_value_of] in Ek, Ev.
        rewrite NF.lookup_update, String.eqb_refl in Ev. inversion Ev; subst.
        rewrite NF.lookup_update in Ek. apply String.eqb_neq in Hvk. rewrite String.eqb_sym, Hvk in Ek.
        assert (Hn' : forall u, In u (flat_map pos_loc ps) -> lookup (update r1 v a) u = None).
        { intros u Hu. rewrite NF.lookup_update. destruct (String.eqb u v) eqn:Euv; [apply String.eqb_eq in Euv; subst; contradiction|].
          apply Hn. right. exact Hu. }
        destruct (proj1 (IH (update r1 v a) Nd2 Hn' Hd') r Hr) as [A [B C]].
        split; [split; [exists a; auto|]|split].
        -- apply (post_ok_ext ps (update r1 v a) r1); auto. intros y Hy. rewrite NF.lookup_update.
           destruct (String.eqb y v) eqn:Eyv; auto. apply String.eqb_eq in Eyv. subst. contradiction.
        -- intros y Hy. rewrite B by (intros C'; apply Hy; right; exact C'). rewrite NF.lookup_update.
           destruct (String.eqb y v) eqn:Eyv; auto. apply String.eqb_eq in Eyv. subst. exfalso. apply Hy. left. auto.
        -- intros u [<-|Hu]; [|apply C; exact Hu]. rewrite B by exact Nv.
           rewrite NF.lookup_update, String.eqb_refl. discriminate.
      * intros [[w [Ew Ek]] Hp].
        assert (Hn' : forall u, In u (flat_map pos_loc ps) -> lookup (update r1 v w) u = None).
        { intros u Hu. rewrite NF.lookup_update. destruct (String.eqb u v) eqn:Euv; [apply String.eqb_eq in Euv; subst; contradiction|].
          apply Hn. right. exact Hu. }
        assert (Hp' : post_ok ps (update r1 v w)).
        { apply (post_ok_ext ps r1); auto. intros y Hy. rewrite NF.lookup_update.
          destruct (String.eqb y v) eqn:Eyv; auto. apply String.eqb_eq in Eyv. subst. contradiction. }
        destruct (proj2 (IH (update r1 v w) Nd2 Hn' Hd') Hp') as [r [Hr [B C]]].
        exists r. split.
        -- cbn [CQ.kleisli]. exists (update r1 v w). split; [cbn [CQ.item_den]; exists w; auto|].
           exists (update r1 v w). split; auto. cbn [CQ.item_den]. split; auto. exists w.
           cbn [eq_left eq_right eq_value_of]. rewrite !NF.lookup_update, String.eqb_refl. apply String.eqb_neq in Hvk. rewrite String.eqb_sym, Hvk. auto.
        -- split.
           ++ intros y Hy. rewrite B by (intros C'; apply Hy; right; exact C'). rewrite NF.lookup_update.
              destruct (String.eqb y v) eqn:Eyv; auto. apply String.eqb_eq in Eyv. subst. exfalso. apply Hy. left. auto.
           ++ intros u [<-|Hu]; [|apply C; exact Hu]. rewrite B by exact Nv.
              rewrite NF.lookup_update, String.eqb_refl. discriminate.
Qed.

Lemma nodup_disj (l m : list string) : NoDup (l ++ m) -> forall x, In x l -> ~ In x m.
Proof.
  induction l as [|a l IH]; simpl; intros Nd x Hx; [contradiction|].
  inversion Nd as [|? ? Na Nd']; subst. destruct Hx as [<-|Hx]; [|apply IH; auto].
  intros C. apply Na. apply in_or_app. auto.
Qed.

Lemma match_pos (rs rn1 : row V) ps : forall t,
  (forall y, In y (flat_map pos_names ps) -> lookup rn1 y = lookup rs y) ->
  (forall k e, In (PClosed k e) ps -> rust_value H e (lookup hf) = rust_value H e (env hs rs)) ->
  (forall k v e, In (PLoc k v e) ps -> rust_value H e (env hf rn1) = rust_value H e (env hs rs)) ->
  cconds (map pos_arg ps) t rn1 ->
  (sconds (map pos_src ps) t rs /\ scomputed H hs (map pos_src ps) t rs <-> post_ok ps rn1).
Proof.
  induction ps as [|p ps IH]; intros t G1 PE LE Hc.
  - destruct t; simpl in *; [tauto|contradiction].
  - destruct t as [|v t]; [destruct p; simpl in Hc; contradiction|].
    assert (G1' : forall y, In y (flat_map pos_names ps) -> lookup rn1 y = lookup rs y)
      by (intros y Hy; apply G1; simpl; apply in_or_app; auto).
    assert (PE' : forall k e, In (PClosed k e) ps -> rust_value H e (lookup hf) = rust_value H e (env hs rs))
      by (intros k e Hin; apply (PE k e); right; exact Hin).
    assert (LE' : forall k w e, In (PLoc k w e) ps -> rust_value H e (env hf rn1) = rust_value H e (env hs rs))
      by (intros k w e Hin; apply (LE k w e); right; exact Hin).
    unfold post_ok. cbn [all_P]. fold (post_ok ps rn1).
    destruct p as [x|x k|c|k|k e|k w e]; cbn [map pos_src pos_arg sconds scomputed cconds] in *;
      destruct Hc as [Hc1 Hc]; rewrite <- (IH t G1' PE' LE' Hc).
    + rewrite <- (G1 x (or_introl eq_refl)), Hc1. tauto.
    + rewrite <- (G1 x (or_introl eq_refl)). split.
      * intros [[Hx Hs] Hcp]. split; [exists v; auto|auto].
      * intros [[a [Ex Ek]] Hrest]. rewrite Hc1 in Ek. inversion Ek; subst. tauto.
    + split; [intros [[-> Hs] Hcp]; auto|intros [_ [Hs Hcp]]; auto].
    + tauto.
    + rewrite <- (PE k e (or_introl eq_refl)). split.
      * intros [Hs [Ev Hcp]]. split; [exists v, v; auto|auto].
      * intros [[a [b [Ek [Eb ->]]]] Hrest]. rewrite Hc1 in Ek. inversion Ek; subst. tauto.
    + rewrite <- (LE k w e (or_introl eq_refl)). split.
      * intros [Hs [Ev Hcp]]. split; [exists v; auto|auto].
      * intros [[a [Ev Ek]] Hrest]. rewrite Hc1 in Ek. inversion Ek; subst. tauto.
Qed.

Lemma fwd_cbound (rs rn0 : row V) ps : forall t,
  (forall y w, In y (flat_map pos_names ps) -> lookup rn0 y = Some w -> lookup rs y = Some w) ->
  (forall k, In k (flat_map pos_gen ps) -> lookup rn0 k = None) ->
  sconds (map pos_src ps) t rs -> cbound (map pos_arg ps) t rn0.
Proof.
  induction ps as [|p ps IH]; intros t Hn Hk Hs.
  - destruct t; simpl in *; auto.
  - destruct t as [|v t]; [destruct p; simpl in Hs; contradiction|].
    assert (Hn' : forall y w, In y (flat_map pos_names ps) -> lookup rn0 y = Some w -> lookup rs y = Some w)
      by (intros y w Hy; apply Hn; simpl; apply in_or_app; auto).
    assert (Hk' : forall k, In k (flat_map pos_gen ps) -> lookup rn0 k = None)
      by (intros k Hy; apply Hk; simpl; apply in_or_app; auto).
    destruct p as [x|x k|c|k|k e|k w e]; cbn [map pos_src pos_arg sconds cbound] in *;
      try (split; [intros w' Ew'; rewrite (Hk _ (or_introl eq_refl)) in Ew'; discriminate|apply IH; auto; tauto]).
    + destruct Hs as [Hx Hs]. split; [|apply IH; auto]. intros w' Ew'.
      rewrite (Hn x w' (or_introl eq_refl) Ew') in Hx. inversion Hx. reflexivity.
    + destruct Hs as [Hx Hs]. split; auto.
Qed.

Lemma snames_src ps : snames (map pos_src ps) = flat_map pos_names ps.
Proof. induction ps as [|p ps IH]; [reflexivity|]. destruct p; simpl; rewrite IH; reflexivity. Qed.

Lemma cnames_arg ps : cnames (map pos_arg ps) = flat_map pos_avar ps.
Proof. induction ps as [|p ps IH]; [reflexivity|]. destruct p; simpl; rewrite IH; reflexivity. Qed.

Lemma noclosed_arg ps : noclosed (map pos_arg ps) = true.
Proof. induction ps as [|p ps IH]; [reflexivity|]. destruct p; simpl; exact IH. Qed.

Lemma avar_split ps y : In y (flat_map pos_avar ps) -> In y (flat_map pos_names ps) \/ In y (flat_map pos_gen ps).
Proof.
  induction ps as [|p ps IH]; simpl; [tauto|]. intros Hy. rewrite !in_app_iff in *.
  destruct Hy as [Hy|Hy]; [|destruct (IH Hy); tauto].
  destruct p; simpl in *; tauto.
Qed.

Lemma loc_gen ps y : In y (flat_map pos_loc ps) -> In y (flat_map pos_gen ps).
Proof.
  induction ps as [|p ps IH]; simpl; [tauto|]. intros Hy. rewrite !in_app_iff in *.
  destruct Hy as [Hy|Hy]; [|right; auto].
  destruct p; simpl in *; tauto.
Qed.

Lemma refs_split ps y : In y (flat_map pos_refs ps) -> In y (flat_map pos_names ps) \/ In y (flat_map pos_avar ps).
Proof.
  induction ps as [|p ps IH]; simpl; [tauto|]. intros Hy. rewrite !in_app_iff in *.
  destruct Hy as [Hy|Hy]; [|destruct (IH Hy); tauto].
  destruct p; simpl in *; tauto.
Qed.

Lemma fv_src ps y : In y (flat_map pos_fv ps) -> In y (flat_map (sarg_names H) (map pos_src ps)).
Proof.
  induction ps as [|p ps IH]; simpl; [tauto|]. intros Hy. rewrite !in_app_iff in *.
  destruct Hy as [Hy|Hy]; [|right; auto].
  destruct p; simpl in *; tauto.
Qed.

Lemma closed_src ps k e : In (PClosed k e) ps -> incl (rust_fv H e) (flat_map (sarg_names H) (map pos_src ps)).
Proof.
  induction ps as [|p ps IH]; simpl; [tauto|]. intros [->|Hin] z Hz; apply in_or_app; [left; exact Hz|].
  right. apply (IH Hin z Hz).
Qed.

Lemma loc_src ps k v e : In (PLoc k v e) ps -> incl (rust_fv H e) (flat_map (sarg_names H) (map pos_src ps)).
Proof.
  induction ps as [|p ps IH]; simpl; [tauto|]. intros [->|Hin] z Hz; apply in_or_app; [left; exact Hz|].
  right. apply (IH Hin z Hz).
Qed.

Lemma binders_atom rel ps y :
  In y (binders_out (atom_items rel ps)) <-> In y (flat_map pos_avar ps) \/ In y (flat_map pos_loc ps).
Proof.
  unfold atom_items. change (CQ.Positive rel (map pos_arg ps) :: flat_map pos_post ps)
    with ([CQ.Positive rel (map pos_arg ps)] ++ flat_map pos_post ps).
  rewrite binders_out_app, binders_post, binders_out_one, in_app_iff. cbn [CQ.item_binders].
  fold (cnames (map pos_arg ps)). rewrite cnames_arg. tauto.
Qed.

Lemma snames_sub (args : list (sarg V Rust)) : incl (snames args) (flat_map (sarg_names H) args).
Proof.
  induction args as [|a args IH]; simpl; [apply incl_refl|]. intros y Hy. apply in_or_app.
  destruct a; simpl in *; try (right; apply IH; exact Hy).
  destruct Hy as [<-|Hy]; [left; left; reflexivity|right; apply IH; exact Hy].
Qed.

Lemma sim_atom rel args ps N N' clause logical local Bs Bn :
  incl (flat_map (sarg_names H) args) R ->
  scan H N clause 0 logical local [] args = NOk (ps, N') ->
  disjointb (snames args) K = true ->
  disjointb (flat_map pos_gen ps) R = true ->
  disjointb (flat_map pos_gen ps) Bn = true ->
  nodupb (flat_map pos_avar ps ++ flat_map pos_loc ps) = true ->
  forallb (pos_ok H Bs (Bs ++ snames args) K) ps = true ->
  sim (SAtom rel args) (atom_items rel ps) Bs Bn.
Proof.
  intros HiR Hscan Hnk HgR HgB Hnd Hok.
  assert (Hsrc := scan_src _ _ _ _ _ _ _ _ _ Hscan). subst args.
  rewrite disjointb_spec in Hnk, HgR, HgB. apply nodupb_NoDup in Hnd.
  rewrite forallb_forall in Hok. rewrite snames_src in Hnk, Hok.
  assert (NdA : NoDup (flat_map pos_avar ps)) by (apply NoDup_app_remove_r in Hnd; exact Hnd).
  assert (NdL : NoDup (flat_map pos_loc ps)) by (apply NoDup_app_remove_l in Hnd; exact Hnd).
  assert (HnR : forall y, In y (flat_map pos_names ps) -> In y R).
  { intros y Hy. apply HiR. rewrite <- snames_src in Hy. apply snames_sub. exact Hy. }
  intros rs0 rn0 Hr.
  assert (Hfirst : forall t y, In y R -> sfirst (map pos_src ps) t y = cfirst (map pos_arg ps) t y)
    by (intros t y Hy; eapply scan_first; [exact Hscan|intros []|intros C; exact (HgR y C Hy)]).
  assert (Hkn0 : forall k, In k (flat_map pos_gen ps) -> lookup rn0 k = None).
  { intros k Hk. destruct (lookup rn0 k) eqn:E; auto. exfalso. apply (HgB k Hk). apply (r_dom_n _ _ _ _ Hr). congruence. }
  (* the two rows agree on surface names other than hoisted ones *)
  assert (G1 : forall t y, In y R -> ~ In y K ->
            lookup (cx (map pos_arg ps) t rn0) y = lookup (sx (map pos_src ps) t rs0) y).
  { intros t y Hy Hk. rewrite cx_lookup, sx_lookup, (r_eq _ _ _ _ Hr y Hy Hk), Hfirst by exact Hy. reflexivity. }
  assert (KN1 : forall t y, In y K -> lookup (cx (map pos_arg ps) t rn0) y = None).
  { intros t y Hk. rewrite cx_lookup, (rel_none_n _ _ _ _ _ Hr Hk). apply cfirst_none. rewrite cnames_arg.
    intros C. apply avar_split in C as [C|C]; [exact (Hnk y C Hk)|exact (HgR y C (HKR y Hk))]. }
  assert (KS : forall t y, In y K -> In y Bs -> lookup (sx (map pos_src ps) t rs0) y = lookup hf y).
  { intros t y Hk Hb. rewrite <- (r_K _ _ _ _ Hr y Hk Hb). destruct (lookup rs0 y) eqn:E.
    - apply sx_keep. exact E.
    - exfalso. apply (r_dom_s _ _ _ _ Hr y); auto. }
  assert (PE : forall t k e, In (PClosed k e) ps ->
            rust_value H e (lookup hf) = rust_value H e (env hs (sx (map pos_src ps) t rs0))).
  { intros t k e Hin. apply value_agree. intros y Hy.
    assert (HyR : In y R) by (apply HiR; apply (closed_src ps k e Hin); exact Hy).
    specialize (Hok _ Hin). simpl in Hok. rewrite hostb_spec in Hok. destruct (Hok y Hy) as [Ok1 Ok2].
    unfold env. destruct (in_dec String.string_dec y K) as [Hk|Hk].
    - assert (Hb : In y Bs) by (destruct (in_app_or _ _ _ (Ok1 Hk)) as [B|B]; [exact B|exfalso; exact (Hnk y B Hk)]).
      assert (Hne : lookup rs0 y <> None) by (apply (r_dom_s _ _ _ _ Hr); exact Hb).
      destruct (lookup rs0 y) as [w|] eqn:Ew; [|contradiction].
      rewrite (sx_keep _ _ _ _ _ Ew). rewrite <- (r_K _ _ _ _ Hr y Hk Hb). exact Ew.
    - assert (Hn : ~ In y (Bs ++ flat_map pos_names ps)) by (apply Ok2; exact Hk).
      rewrite sx_lookup. destruct (lookup rs0 y) eqn:E.
      + exfalso. apply Hn. apply in_or_app. left. apply (r_dom_s _ _ _ _ Hr). congruence.
      + rewrite sfirst_none by (rewrite snames_src; intros C; apply Hn; apply in_or_app; auto).
        apply HH; auto. }
  assert (LE : forall t k v e, In (PLoc k v e) ps ->
            rust_value H e (env hf (cx (map pos_arg ps) t rn0)) = rust_value H e (env hs (sx (map pos_src ps) t rs0))).
  { intros t k v e Hin. apply value_agree. intros y Hy.
    assert (HyR : In y R) by (apply HiR; apply (loc_src ps k v e Hin); exact Hy).
    specialize (Hok _ Hin). simpl in Hok. rewrite validb_spec in Hok.
    unfold env. destruct (in_dec String.string_dec y K) as [Hk|Hk].
    - assert (Hb : In y Bs) by (destruct (in_app_or _ _ _ (Hok y Hy Hk)) as [B|B]; [exact B|exfalso; exact (Hnk y B Hk)]).
      assert (Hne : lookup rs0 y <> None) by (apply (r_dom_s _ _ _ _ Hr); exact Hb).
      destruct (lookup rs0 y) as [w|] eqn:Ew; [|contradiction].
      rewrite (KN1 t y Hk), (sx_keep _ _ _ _ _ Ew). rewrite <- (r_K _ _ _ _ Hr y Hk Hb), Ew. reflexivity.
    - rewrite (G1 t y HyR Hk). destruct (lookup (sx _ t rs0) y); auto. }
  assert (Hrel : forall t r, cconds (map pos_arg ps) t (cx (map pos_arg ps) t rn0) ->
            (forall y, ~ In y (flat_map pos_loc ps) -> lookup r y = lookup (cx (map pos_arg ps) t rn0) y) ->
            (forall v, In v (flat_map pos_loc ps) -> lookup r v <> None) ->
            Rel (Bs ++ sbinders (SAtom rel (map pos_src ps))) (Bn ++ binders_out (atom_items rel ps))
                (sx (map pos_src ps) t rs0) r).
  { intros t r Hc Hrow Hloc.
    assert (Hlen : List.length (map pos_src ps) = List.length t)
      by (rewrite length_map, <- (length_map pos_arg ps); exact (cconds_len _ _ _ Hc)).
    assert (Hlen' : List.length (map pos_arg ps) = List.length t) by exact (cconds_len _ _ _ Hc).
    change (sbinders (SAtom rel (map pos_src ps))) with (snames (V:=V) (Rust:=Rust) (map pos_src ps)).
    constructor.
    - intros y. rewrite in_app_iff, sx_lookup, (r_dom_s _ _ _ _ Hr y).
      destruct (lookup rs0 y) eqn:E; [split; [discriminate|auto]|].
      rewrite <- (sfirst_some _ _ y Hlen). split; [intros [C|C]; [congruence|exact C]|auto].
    - intros y. rewrite in_app_iff, binders_atom. destruct (in_dec String.string_dec y (flat_map pos_loc ps)) as [Hl|Hl].
      + split; [intros _; apply Hloc; exact Hl|auto].
      + rewrite (Hrow y Hl), cx_lookup, (r_dom_n _ _ _ _ Hr y).
        destruct (lookup rn0 y) eqn:E; [split; [discriminate|auto]|].
        rewrite <- cnames_arg, <- (cfirst_some _ _ y Hlen'). split; [intros [C|[C|C]]; [congruence|exact C|contradiction]|auto].
    - intros y Hy Hk. rewrite Hrow by (intros C; exact (HgR y (loc_gen ps y C) Hy)). apply G1; auto.
    - intros y Hk Hb. apply in_app_or in Hb as [Hb|Hb]; [apply KS; auto|].
      rewrite snames_src in Hb. exfalso. exact (Hnk y Hb Hk).
    - intros y Hk Hb. apply in_app_or in Hb as [Hb|Hb]; [exact (r_Kn _ _ _ _ Hr y Hk Hb)|].
      apply binders_atom in Hb as [Hb|Hb].
      + apply avar_split in Hb as [Hb|Hb]; [exact (Hnk y Hb Hk)|exact (HgR y Hb (HKR y Hk))].
      + exact (HgR y (loc_gen ps y Hb) (HKR y Hk)). }
  assert (Hloc_none : forall t v, In v (flat_map pos_loc ps) -> lookup (cx (map pos_arg ps) t rn0) v = None).
  { intros t v Hv. rewrite cx_lookup, (Hkn0 v (loc_gen ps v Hv)). apply cfirst_none. rewrite cnames_arg.
    intros C. exact (nodup_disj _ _ Hnd v C Hv). }
  assert (Hld : forall v, In v (flat_map pos_loc ps) -> ~ In v (flat_map pos_refs ps ++ flat_map pos_fv ps)).
  { intros v Hv C. apply in_app_or in C as [C|C].
    - apply refs_split in C as [C|C]; [exact (HgR v (loc_gen ps v Hv) (HnR v C))|exact (nodup_disj _ _ Hnd v C Hv)].
    - exact (HgR v (loc_gen ps v Hv) (HiR v (fv_src ps v C))). }
  assert (G1n : forall t y, In y (flat_map pos_names ps) ->
            lookup (cx (map pos_arg ps) t rn0) y = lookup (sx (map pos_src ps) t rs0) y)
    by (intros t y Hy; apply G1; [apply HnR; exact Hy|intros C; exact (Hnk y Hy C)]).
  assert (NdC : NoDup (cnames (map pos_arg ps))) by (rewrite cnames_arg; exact NdA).
  unfold atom_items. split.
  - intros rs Hs. cbn [sitem_den] in Hs. destruct Hs as [ts [Ets [t [Ht [Hb Hcm]]]]].
    apply sbind_iff in Hb as [-> Hsc].
    assert (Hcb : cbound (map pos_arg ps) t rn0).
    { apply (fwd_cbound (sx (map pos_src ps) t rs0) rn0 ps t); auto.
      intros y w Hy Ew. apply sx_keep. rewrite <- (r_eq _ _ _ _ Hr y (HnR y Hy) (fun C => Hnk y Hy C)). exact Ew. }
    assert (Hcc := cconds_cx _ t rn0 NdC Hcb).
    assert (Hpo : post_ok ps (cx (map pos_arg ps) t rn0))
      by (apply (proj1 (match_pos _ _ ps t (G1n t) (PE t) (LE t) Hcc)); auto).
    destruct (proj2 (post_sem ps _ NdL (Hloc_none t) Hld) Hpo) as [r [Hk [Hrow Hl]]].
    exists r. split.
    + cbn [CQ.kleisli]. exists (cx (map pos_arg ps) t rn0). split; [|exact Hk].
      cbn [CQ.item_den]. exists ts. split; auto. exists t. split; auto. apply (atom_den_iff H hf _ (noclosed_arg ps)). auto.
    + apply Hrel; auto.
  - intros rn Hn. cbn [CQ.kleisli] in Hn. destruct Hn as [r1 [Hp Hk]]. cbn [CQ.item_den] in Hp.
    destruct Hp as [ts [Ets [t [Ht Ha]]]]. apply (atom_den_iff H hf _ (noclosed_arg ps)) in Ha as [-> Hcc].
    destruct (proj1 (post_sem ps _ NdL (Hloc_none t) Hld) rn Hk) as [Hpo [Hrow Hl]].
    destruct (proj2 (match_pos _ _ ps t (G1n t) (PE t) (LE t) Hcc) Hpo) as [Hsc Hcm].
    exists (sx (map pos_src ps) t rs0). split.
    + cbn [sitem_den]. exists ts. split; auto. exists t. split; auto. split; [apply sbind_iff; auto|exact Hcm].
    + apply Hrel; auto.
Qed.

(** *** Blocks *)

Lemma common_incl {A} (f : A -> list string) bs b : In b bs -> incl (CQ.common (map f bs)) (f b).
Proof.
  induction bs as [|b0 bs IH]; [intros []|]. intros Hin.
  destruct bs as [|b1 bs].
  - destruct Hin as [<-|[]]. apply incl_refl.
  - change (CQ.common (map f (b0 :: b1 :: bs))) with
      (filter (fun x => mem x (CQ.common (map f (b1 :: bs)))) (f b0)).
    intros x Hx. apply filter_In in Hx as [Hx Hm]. destruct Hin as [<-|Hin]; [exact Hx|].
    apply mem_In in Hm. apply (IH Hin x Hm).
Qed.

Lemma mem_keep {W} (rho : row W) S C x : domeq rho S ->
  (mem x (dom rho ++ C) = true <-> In x S \/ In x C).
Proof. intros D. rewrite mem_In, in_app_iff, In_dom, <- (D x). tauto. Qed.

Lemma rel_restrict Bs Bn Bsb Bnb Cs Cn rs0 rn0 rs' rn' :
  Rel Bs Bn rs0 rn0 -> Rel (Bs ++ Bsb) (Bn ++ Bnb) rs' rn' ->
  incl Cs Bsb -> incl Cn Bnb -> (forall x, In x Cn -> ~ In x K) ->
  (forall x, In x R -> ~ In x K -> (In x Cn <-> In x Cs)) ->
  Rel (Bs ++ Cs) (Bn ++ Cn) (restrict rs' (dom rs0 ++ Cs)) (restrict rn' (dom rn0 ++ Cn)).
Proof.
  intros Hr Hb Ics Icn HcK Hsame.
  pose proof (r_dom_s _ _ _ _ Hr) as D0s. pose proof (r_dom_n _ _ _ _ Hr) as D0n.
  pose proof (r_dom_s _ _ _ _ Hb) as Ds. pose proof (r_dom_n _ _ _ _ Hb) as Dn.
  constructor.
  - intros y. rewrite NF.lookup_restrict. destruct (mem y (dom rs0 ++ Cs)) eqn:M.
    + apply (mem_keep rs0 Bs Cs y D0s) in M. rewrite in_app_iff. split; [|tauto].
      intros _. apply Ds. apply in_app_iff. destruct M as [M|M]; auto.
    + rewrite in_app_iff. split; [|tauto]. intros C. exfalso.
      assert (Hm : mem y (dom rs0 ++ Cs) = true) by (apply (mem_keep rs0 Bs Cs y D0s); exact C). congruence.
  - intros y. rewrite NF.lookup_restrict. destruct (mem y (dom rn0 ++ Cn)) eqn:M.
    + apply (mem_keep rn0 Bn Cn y D0n) in M. rewrite in_app_iff. split; [|tauto].
      intros _. apply Dn. apply in_app_iff. destruct M as [M|M]; auto.
    + rewrite in_app_iff. split; [|tauto]. intros C. exfalso.
      assert (Hm : mem y (dom rn0 ++ Cn) = true) by (apply (mem_keep rn0 Bn Cn y D0n); exact C). congruence.
  - intros y Hy Hk. rewrite !NF.lookup_restrict, (r_eq _ _ _ _ Hb y Hy Hk).
    assert (E : mem y (dom rn0 ++ Cn) = mem y (dom rs0 ++ Cs)).
    { destruct (mem y (dom rs0 ++ Cs)) eqn:Ms.
      - apply (mem_keep rs0 Bs Cs y D0s) in Ms. apply (mem_keep rn0 Bn Cn y D0n).
        destruct Ms as [Ms|Ms]; [left|right; apply Hsame; auto].
        apply D0n. rewrite (r_eq _ _ _ _ Hr y Hy Hk). apply D0s. exact Ms.
      - destruct (mem y (dom rn0 ++ Cn)) eqn:Mn; auto. exfalso.
        apply (mem_keep rn0 Bn Cn y D0n) in Mn.
        assert (Hm : mem y (dom rs0 ++ Cs) = true).
        { apply (mem_keep rs0 Bs Cs y D0s). destruct Mn as [Mn|Mn]; [left|right; apply Hsame; auto].
          apply D0s. rewrite <- (r_eq _ _ _ _ Hr y Hy Hk). apply D0n. exact Mn. }
        congruence. }
    rewrite E. reflexivity.
  - intros y Hk Hy. rewrite NF.lookup_restrict.
    assert (Hm : mem y (dom rs0 ++ Cs) = true) by (apply (mem_keep rs0 Bs Cs y D0s); apply in_app_iff; exact Hy).
    rewrite Hm. apply (r_K _ _ _ _ Hb y Hk). apply in_app_iff in Hy as [Hy|Hy]; apply in_app_iff; auto.
  - intros y Hk Hy. apply in_app_iff in Hy as [Hy|Hy]; [exact (r_Kn _ _ _ _ Hr y Hk Hy)|exact (HcK y Hy Hk)].
Qed.

Lemma branches_fwd Bs Bn bs bs' rs0 rn0 r' : Forall2 (fun b b' => bsim b b' Bs Bn) bs bs' ->
  Rel Bs Bn rs0 rn0 ->
  any_P (fun b => kl SDen b rs0 r') bs ->
  exists rn', any_P (fun b' => CQ.kleisli IDen b' rn0 rn') bs' /\
    exists b b', In b bs /\ In b' bs' /\ Rel (Bs ++ flat_map sbinders b) (Bn ++ binders_out b') r' rn'.
Proof.
  intros F Hr. induction F as [|b b' bs bs' Hs F IH]; simpl; [tauto|]. intros [Hb|Hb].
  - destruct (proj1 (Hs _ _ Hr) r' Hb) as [rn' [Hk Hrel]]. exists rn'. split; [left; exact Hk|].
    exists b, b'. auto.
  - destruct (IH Hb) as [rn' [Ha [c [c' [Hc [Hc' Hrel]]]]]]. exists rn'. split; [right; exact Ha|].
    exists c, c'. auto.
Qed.

Lemma branches_bwd Bs Bn bs bs' rs0 rn0 rn' : Forall2 (fun b b' => bsim b b' Bs Bn) bs bs' ->
  Rel Bs Bn rs0 rn0 ->
  any_P (fun b' => CQ.kleisli IDen b' rn0 rn') bs' ->
  exists r', any_P (fun b => kl SDen b rs0 r') bs /\
    exists b b', In b bs /\ In b' bs' /\ Rel (Bs ++ flat_map sbinders b) (Bn ++ binders_out b') r' rn'.
Proof.
  intros F Hr. induction F as [|b b' bs bs' Hs F IH]; simpl; [tauto|]. intros [Hb|Hb].
  - destruct (proj2 (Hs _ _ Hr) rn' Hb) as [r' [Hk Hrel]]. exists r'. split; [left; exact Hk|].
    exists b, b'. auto.
  - destruct (IH Hb) as [r' [Ha [c [c' [Hc [Hc' Hrel]]]]]]. exists r'. split; [right; exact Ha|].
    exists c, c'. auto.
Qed.

Lemma first_fwd Bs Bn bs bs' rs0 rn0 r' : Forall2 (fun b b' => bsim b b' Bs Bn) bs bs' ->
  Rel Bs Bn rs0 rn0 ->
  first_P (fun b r => kl SDen b rs0 r) bs r' ->
  exists rn', first_P (fun b' r => CQ.kleisli IDen b' rn0 r) bs' rn' /\
    exists b b', In b bs /\ In b' bs' /\ Rel (Bs ++ flat_map sbinders b) (Bn ++ binders_out b') r' rn'.
Proof.
  intros F Hr. induction F as [|b b' bs bs' Hs F IH]; simpl; [tauto|]. intros [Hb|[Hn Hb]].
  - destruct (proj1 (Hs _ _ Hr) r' Hb) as [rn' [Hk Hrel]]. exists rn'. split; [left; exact Hk|].
    exists b, b'. auto.
  - destruct (IH Hb) as [rn' [Ha [c [c' [Hc [Hc' Hrel]]]]]]. exists rn'. split.
    + right. split; [|exact Ha]. intros z Hz. destruct (proj2 (Hs _ _ Hr) z Hz) as [rs [Hrs _]]. exact (Hn rs Hrs).
    + exists c, c'. auto.
Qed.

Lemma first_bwd Bs Bn bs bs' rs0 rn0 rn' : Forall2 (fun b b' => bsim b b' Bs Bn) bs bs' ->
  Rel Bs Bn rs0 rn0 ->
  first_P (fun b' r => CQ.kleisli IDen b' rn0 r) bs' rn' ->
  exists r', first_P (fun b r => kl SDen b rs0 r) bs r' /\
    exists b b', In b bs /\ In b' bs' /\ Rel (Bs ++ flat_map sbinders b) (Bn ++ binders_out b') r' rn'.
Proof.
  intros F Hr. induction F as [|b b' bs bs' Hs F IH]; simpl; [tauto|]. intros [Hb|[Hn Hb]].
  - destruct (proj2 (Hs _ _ Hr) rn' Hb) as [r' [Hk Hrel]]. exists r'. split; [left; exact Hk|].
    exists b, b'. auto.
  - destruct (IH Hb) as [r' [Ha [c [c' [Hc [Hc' Hrel]]]]]]. exists r'. split.
    + right. split; [|exact Ha]. intros z Hz. destruct (proj1 (Hs _ _ Hr) z Hz) as [rn [Hrn _]]. exact (Hn rn Hrn).
    + exists c, c'. auto.
Qed.

Lemma same_on_spec a b : same_on R K a b = true -> forall x, In x R -> ~ In x K -> (In x a <-> In x b).
Proof.
  unfold same_on. rewrite forallb_forall. intros Hs x Hx Hk. specialize (Hs x Hx).
  rewrite (proj2 (mem_In x R) Hx) in Hs. apply mem_false in Hk. rewrite Hk in Hs. simpl in Hs.
  apply Bool.eqb_prop in Hs. rewrite <- !mem_In, Hs. tauto.
Qed.

Lemma sim_block k bs bs' Bs Bn : Forall2 (fun b b' => bsim b b' Bs Bn) bs bs' ->
  disjointb (CQ.common (map binders_out bs')) K = true ->
  same_on R K (CQ.common (map binders_out bs')) (CQ.common (map (flat_map sbinders) bs)) = true ->
  sim (SBlock k bs) [CQ.Block k bs'] Bs Bn.
Proof.
  intros F HcK Hs rs0 rn0 Hr. rewrite binders_out_one.
  rewrite disjointb_spec in HcK. pose proof (same_on_spec _ _ Hs) as Hsame.
  cbn [sbinders CQ.item_binders]. change (map (flat_map CQ.item_binders) bs') with (map binders_out bs').
  assert (Hfin : forall b b' r' rn', In b bs -> In b' bs' ->
            Rel (Bs ++ flat_map sbinders b) (Bn ++ binders_out b') r' rn' ->
            Rel (Bs ++ CQ.common (map (flat_map sbinders) bs)) (Bn ++ CQ.common (map binders_out bs'))
                (restrict r' (dom rs0 ++ CQ.common (map (flat_map sbinders) bs)))
                (restrict rn' (dom rn0 ++ CQ.common (map binders_out bs')))).
  { intros b b' r' rn' Hb Hb' Hrel. apply (rel_restrict Bs Bn (flat_map sbinders b) (binders_out b')); auto.
    - apply common_incl. exact Hb.
    - apply common_incl. exact Hb'. }
  destruct k; split.
  - intros rs [r' [Ha ->]]. destruct (branches_fwd _ _ _ _ _ _ _ F Hr Ha) as [rn' [Hn [b [b' [Hb [Hb' Hrel]]]]]].
    exists (restrict rn' (dom rn0 ++ CQ.common (map binders_out bs'))). split.
    + apply kleisli_one. cbn [CQ.item_den]. exists rn'. split; auto.
    + eapply Hfin; eauto.
  - intros rn Hn. apply kleisli_one in Hn. cbn [CQ.item_den] in Hn. destruct Hn as [rn' [Ha ->]].
    destruct (branches_bwd _ _ _ _ _ _ _ F Hr Ha) as [r' [Hs' [b [b' [Hb [Hb' Hrel]]]]]].
    exists (restrict r' (dom rs0 ++ CQ.common (map (flat_map sbinders) bs))). split.
    + cbn [sitem_den]. exists r'. auto.
    + eapply Hfin; eauto.
  - intros rs [r' [Ha ->]]. destruct (first_fwd _ _ _ _ _ _ _ F Hr Ha) as [rn' [Hn [b [b' [Hb [Hb' Hrel]]]]]].
    exists (restrict rn' (dom rn0 ++ CQ.common (map binders_out bs'))). split.
    + apply kleisli_one. cbn [CQ.item_den]. exists rn'. split; auto.
    + eapply Hfin; eauto.
  - intros rn Hn. apply kleisli_one in Hn. cbn [CQ.item_den] in Hn. destruct Hn as [rn' [Ha ->]].
    destruct (first_bwd _ _ _ _ _ _ _ F Hr Ha) as [r' [Hs' [b [b' [Hb [Hb' Hrel]]]]]].
    exists (restrict r' (dom rs0 ++ CQ.common (map (flat_map sbinders) bs))). split.
    + cbn [sitem_den]. exists r'. auto.
    + eapply Hfin; eauto.
Qed.

(** *** The translation of items, bodies and blocks *)

Definition caps_ext (st st' : tstate (V:=V) (Rust:=Rust)) : Prop := exists l, t_caps st' = t_caps st ++ l.
Definition CapsOK (st : tstate (V:=V) (Rust:=Rust)) : Prop :=
  forall n c e, In (n, CapLet c e) (t_caps st) -> capsem H hf c e.

Lemma caps_ext_refl st : caps_ext st st.
Proof. exists []. rewrite app_nil_r. reflexivity. Qed.

Lemma caps_ext_trans a b c : caps_ext a b -> caps_ext b c -> caps_ext a c.
Proof. intros [l1 E1] [l2 E2]. exists (l1 ++ l2). rewrite E2, E1, app_assoc. reflexivity. Qed.

Lemma CapsOK_mono a b : caps_ext a b -> CapsOK b -> CapsOK a.
Proof. intros [l E] Hb n c e Hin. apply (Hb n). rewrite E. apply in_or_app. auto. Qed.

Lemma bsim_nil Bs Bn : bsim [] [] Bs Bn.
Proof.
  intros rs0 rn0 Hr. cbn [flat_map binders_out]. unfold binders_out. simpl. split.
  - intros rs ->. exists rn0. split; [reflexivity|apply rel_app_nil; exact Hr].
  - intros rn ->. exists rs0. split; [reflexivity|apply rel_app_nil; exact Hr].
Qed.

Lemma bsim_cons i b out1 out2 Bs Bn : sim i out1 Bs Bn ->
  bsim b out2 (Bs ++ sbinders i) (Bn ++ binders_out out1) -> bsim (i :: b) (out1 ++ out2) Bs Bn.
Proof.
  intros Hi Hb rs0 rn0 Hr.
  assert (Es : Bs ++ flat_map sbinders (i :: b) = (Bs ++ sbinders i) ++ flat_map sbinders b)
    by (simpl; rewrite app_assoc; reflexivity).
  assert (En : Bn ++ binders_out (out1 ++ out2) = (Bn ++ binders_out out1) ++ binders_out out2)
    by (rewrite binders_out_app, app_assoc; reflexivity).
  rewrite Es, En. split.
  - intros rs [r1 [H1 H2]]. destruct (proj1 (Hi _ _ Hr) r1 H1) as [rn1 [K1 R1]].
    destruct (proj1 (Hb _ _ R1) rs H2) as [rn [K2 R2]]. exists rn. split; auto.
    apply kleisli_app. exists rn1. auto.
  - intros rn Hn. apply kleisli_app in Hn as [rn1 [K1 K2]].
    destruct (proj2 (Hi _ _ Hr) rn1 K1) as [r1 [H1 R1]].
    destruct (proj2 (Hb _ _ R1) rn K2) as [rs [H2 R2]]. exists rs. split; auto. exists r1. auto.
Qed.

Definition item_okF (F : item_fn (V:=V) (Rust:=Rust)) (i : sitem) : Prop :=
  forall Bs Bn st clause out st', F Bs Bn st clause i = NOk (out, st') ->
    caps_ext st st' /\ (CapsOK st' -> incl (sitem_names H i) R -> sim i out Bs Bn).

Lemma body_ok F b : Forall (item_okF F) b ->
  forall Bs Bn st clause out st', n_body_with F b Bs Bn st clause = NOk (out, st') ->
    caps_ext st st' /\ (CapsOK st' -> incl (flat_map (sitem_names H) b) R -> bsim b out Bs Bn).
Proof.
  induction b as [|i b IH]; intros Hf Bs Bn st clause out st' E; simpl in E.
  - inversion E; subst. split; [apply caps_ext_refl|intros _ _; apply bsim_nil].
  - inversion Hf as [|? ? Hi Hb]; subst.
    nbn E r1 E1. nbn E r2 E2. inversion E; subst. destruct r1 as [out1 st1], r2 as [out2 st2]. simpl in *.
    destruct (Hi _ _ _ _ _ _ E1) as [X1 S1]. destruct (IH Hb _ _ _ _ _ _ E2) as [X2 S2].
    split; [eapply caps_ext_trans; eauto|]. intros Ok Hn.
    apply bsim_cons.
    + apply S1; [eapply CapsOK_mono; eauto|intros z Hz; apply Hn; apply in_or_app; auto].
    + apply S2; auto. intros z Hz; apply Hn; apply in_or_app; auto.
Qed.

Lemma branches_ok F logical Bs Bn bs : Forall (Forall (fun i => forall lb, item_okF (F lb) i)) bs ->
  forall st bs' st', n_branches_with H F logical Bs Bn bs st = NOk (bs', st') ->
    caps_ext st st' /\ (CapsOK st' -> incl (flat_map (flat_map (sitem_names H)) bs) R ->
                        Forall2 (fun b b' => bsim b b' Bs Bn) bs bs').
Proof.
  induction bs as [|b bs IH]; intros Hf st bs' st' E; simpl in E.
  - inversion E; subst. split; [apply caps_ext_refl|intros _ _; constructor].
  - inversion Hf as [|? ? Hb Hbs]; subst.
    nbn E rb Eb. nbn E rs Er. inversion E; subst. destruct rb as [outb stb], rs as [outs sts]. simpl in *.
    assert (Hb' : Forall (item_okF (F (logical ++ flat_map sbinders b))) b)
      by (eapply Forall_impl; [|exact Hb]; intros i Hi; apply Hi).
    destruct (body_ok _ _ Hb' _ _ _ _ _ _ Eb) as [X1 S1]. destruct (IH Hbs _ _ _ Er) as [X2 S2].
    assert (X1' : caps_ext st stb) by exact X1.
    assert (X2' : caps_ext stb sts) by exact X2.
    split; [eapply caps_ext_trans; eauto|]. intros Ok Hn. constructor.
    + apply S1; [apply (CapsOK_mono _ _ X2' Ok)|intros z Hz; apply Hn; apply in_or_app; auto].
    + apply S2; auto. intros z Hz; apply Hn; apply in_or_app; auto.
Qed.

Definition item_ok (cx : ctx) (i : sitem) : Prop :=
  forall logical inb, item_okF (fun Bs Bn st clause i => n_item H rvar cx logical inb Bs Bn st clause i) i.

Lemma n_item_ok cx : c_R cx = R -> c_K cx = K -> forall i, item_ok cx i.
Proof.
  intros ER EK i. induction i as [rel args|rel args|p|e|x e|x e|k bs IH] using sitem_ind';
    intros logical inb Bs Bn st clause out st' E; cbn [n_item] in E; rewrite ?ER, ?EK in E.
  - (* atom *)
    destruct (assoc (c_decls cx) rel) as [cols|]; [|discriminate].
    nbn E u1 G1. nbn E r Es. nbn E u2 G2. nbn E u3 G3. nbn E u4 G4. inversion E; subst. clear E.
    destruct r as [ps N']. simpl in *. split; [exists []; simpl; rewrite app_nil_r; reflexivity|]. intros _ Hn.
    apply nguard_ok in G2. apply nguard_ok in G3. apply nguard_ok in G4.
    apply andb_true_iff in G3 as [G3 Gn]. apply andb_true_iff in G3 as [Gr Gb].
    eapply sim_atom; eauto.
  - (* negation *)
    destruct (assoc (c_decls cx) rel) as [cols|]; [|discriminate].
    nbn E u1 G1. nbn E nargs En. inversion E; subst. split; [apply caps_ext_refl|]. intros _ Hn.
    apply sim_neg; auto.
  - (* where *)
    nbn E c Ep. nbn E c' Er. inversion E; subst. split; [apply caps_ext_refl|]. intros _ Hn.
    eapply sim_where; eauto.
  - (* if *)
    destruct (inb && disjointb (rust_fv H e) logical).
    + nbn E c Ec. nbn E u G. inversion E; subst. split; [exists [(t_o st, CapLet c e)]; reflexivity|].
      intros Ok Hn. apply nguard_ok in G. apply andb_true_iff in G as [G Gb]. apply andb_true_iff in G as [Gh Gr].
      apply negb_true_iff, mem_false in Gb. apply sim_if_cap; auto.
      apply (Ok (t_o st)). simpl. apply in_or_app. right. left. reflexivity.
    + nbn E u G. inversion E; subst. split; [apply caps_ext_refl|]. intros _ Hn.
      apply nguard_ok in G. apply sim_if; auto.
  - (* let *)
    nbn E u0 G0. apply nguard_ok, negb_true_iff, mem_false in G0.
    assert (Hfv : incl (sitem_names H (SLet x e)) R -> incl (rust_fv H e) R)
      by (intros Hn z Hz; apply Hn; simpl; apply in_or_app; auto).
    destruct (inb && disjointb (rust_fv H e) logical).
    + nbn E c Ec. nbn E u G. inversion E; subst. split; [exists [(t_o st, CapLet c e)]; reflexivity|].
      intros Ok Hn. apply nguard_ok in G. apply andb_true_iff in G as [G Gb]. apply andb_true_iff in G as [Gh Gr].
      apply negb_true_iff, mem_false in Gb. apply sim_let_cap; auto.
      apply (Ok (t_o st)). simpl. apply in_or_app. right. left. reflexivity.
    + nbn E u G. inversion E; subst. split; [apply caps_ext_refl|]. intros _ Hn.
      apply nguard_ok in G. apply sim_let; auto.
  - (* for *)
    nbn E u0 G0. inversion E; subst. split; [apply caps_ext_refl|]. intros _ Hn.
    apply nguard_ok, andb_true_iff in G0 as [G0 Gv]. apply negb_true_iff, mem_false in G0.
    apply sim_for; auto. intros z Hz; apply Hn; simpl; apply in_or_app; auto.
  - (* block *)
    nbn E r Eb. nbn E u G. inversion E; subst. destruct r as [bs' st1]. simpl in *.
    assert (Hf : Forall (Forall (fun i => forall lb, item_okF (fun Bs Bn st clause i => n_item H rvar cx lb true Bs Bn st clause i) i)) bs).
    { eapply Forall_impl; [|exact IH]. intros b Hb. eapply Forall_impl; [|exact Hb]. intros i Hi lb. apply Hi. }
    destruct (branches_ok _ _ _ _ _ Hf _ _ _ Eb) as [X S]. split; [exact X|]. intros Ok Hn.
    apply nguard_ok in G. apply andb_true_iff in G as [G Gs]. apply andb_true_iff in G as [_ Gk].
    apply sim_block; auto.
Qed.

(** *** The top-level body: hoisted captures produce no clause *)

Lemma rel_hoist Bs Bn rs0 rn0 x e v : Rel Bs Bn rs0 rn0 -> incl (rust_fv H e) R ->
  hostb Bs K (rust_fv H e) = true -> capsem H hf (binder_name x) e -> (forall y, x = Some y -> In y K) ->
  rust_value H e (env hs rs0) = Some v -> Rel (Bs ++ opt_names x) Bn (sbind_opt x rs0 v) rn0.
Proof.
  intros Hr Hi Hh [w [Ew Ev]] HxK Hv.
  assert (Evw : v = w).
  { rewrite <- (value_agree e _ _ (host_agree_e Bs Bn rs0 rn0 e Hr Hi Hh)) in Hv. congruence. }
  subst w. destruct x as [y|]; cbn [sbind_opt opt_names binder_name] in *.
  - assert (Hy : In y K) by (apply HxK; reflexivity).
    destruct Hr as [Ds Dn Eq Kk Kn]. constructor; auto.
    + intros z. rewrite in_app_iff, NF.lookup_update. simpl. destruct (String.eqb z y) eqn:E.
      * apply String.eqb_eq in E; subst. split; [discriminate|auto].
      * apply String.eqb_neq in E. rewrite <- (Ds z). split; [intros [A|[A|[]]]; [auto|congruence]|auto].
    + intros z Hz Hk. rewrite NF.lookup_update. destruct (String.eqb z y) eqn:E; [apply String.eqb_eq in E; subst; contradiction|auto].
    + intros z Hk Hz. rewrite NF.lookup_update. destruct (String.eqb z y) eqn:E.
      * apply String.eqb_eq in E; subst. congruence.
      * apply in_app_or in Hz as [Hz|[Hz|[]]]; [auto|subst; rewrite String.eqb_refl in E; discriminate].
  - rewrite app_nil_r. exact Hr.
Qed.

Definition HGs (hoisted : list nat) (b : list sitem) (index : nat) : Prop :=
  forall j e, nth_error b j = Some (SIf e) -> In (index + j) hoisted -> rust_test H e (lookup hf) = Some true.

Definition HLs (hoisted : list nat) (b : list sitem) (index : nat) : Prop :=
  forall j x e, nth_error b j = Some (SLet x e) -> In (index + j) hoisted ->
    capsem H hf (binder_name x) e /\ (forall y, x = Some y -> In y K).

Lemma HGs_tail hoisted i b index : HGs hoisted (i :: b) index -> HGs hoisted b (S index).
Proof. intros Hg j e Hj Hin. apply (Hg (S j)); auto. rewrite Nat.add_succ_r. exact Hin. Qed.

Lemma HLs_tail hoisted i b index : HLs hoisted (i :: b) index -> HLs hoisted b (S index).
Proof. intros Hg j x e Hj Hin. apply (Hg (S j)); auto. rewrite Nat.add_succ_r. exact Hin. Qed.

Lemma HGs_cons hoisted i b index : (forall e, i = SIf e -> In index hoisted -> rust_test H e (lookup hf) = Some true) ->
  HGs hoisted b (S index) -> HGs hoisted (i :: b) index.
Proof.
  intros H0 Hg [|j] e Hj Hin; simpl in Hj.
  - inversion Hj; subst. apply H0; auto. rewrite Nat.add_0_r in Hin. exact Hin.
  - apply (Hg j); auto. rewrite Nat.add_succ_r in Hin. exact Hin.
Qed.

Lemma n_top_ok cx logical hoisted : c_R cx = R -> c_K cx = K ->
  forall b index Bs Bn st clause out st' Bs' Bn',
  n_top H rvar cx logical hoisted Bs Bn st index clause b = NOk (out, st', Bs', Bn') ->
  caps_ext st st' /\
  (CapsOK st' -> incl (flat_map (sitem_names H) b) R -> HLs hoisted b index ->
   forall rs0 rn0, Rel Bs Bn rs0 rn0 ->
   (forall rs, kl SDen b rs0 rs ->
      exists rn, CQ.kleisli IDen out rn0 rn /\ Rel Bs' Bn' rs rn /\ HGs hoisted b index) /\
   (HGs hoisted b index -> forall rn, CQ.kleisli IDen out rn0 rn ->
      exists rs, kl SDen b rs0 rs /\ Rel Bs' Bn' rs rn)).
Proof.
  intros ER EK. induction b as [|i b IH]; intros index Bs Bn st clause out st' Bs' Bn' E; simpl in E.
  - inversion E; subst. split; [apply caps_ext_refl|]. intros Ok Hn HL rs0 rn0 Hr. split.
    + intros rs ->. exists rn0. split; [reflexivity|]. split; [exact Hr|]. intros [|j] e Hj; discriminate.
    + intros _ rn ->. exists rs0. split; [reflexivity|exact Hr].
  - rewrite ?ER, ?EK in E.
    assert (Hn_i : incl (flat_map (sitem_names H) (i :: b)) R -> incl (sitem_names H i) R)
      by (intros Hn z Hz; apply Hn; simpl; apply in_or_app; auto).
    assert (Hn_b : incl (flat_map (sitem_names H) (i :: b)) R -> incl (flat_map (sitem_names H) b) R)
      by (intros Hn z Hz; apply Hn; simpl; apply in_or_app; auto).
    destruct (existsb (Nat.eqb index) hoisted) eqn:Eh.
    + assert (Hin : In index hoisted).
      { apply existsb_exists in Eh as [m [Hm Em]]. apply Nat.eqb_eq in Em. subst. exact Hm. }
      destruct i as [rel args|rel args|p|e|x e|x e|k bs]; try discriminate.
      * (* hoisted guard *)
        nbn E u G. apply nguard_ok in G. destruct (IH _ _ _ _ _ _ _ _ _ E) as [X S]. split; [exact X|].
        intros Ok Hn HL rs0 rn0 Hr.
        assert (Ht : rust_test H e (env hs rs0) = rust_test H e (lookup hf)).
        { symmetry. apply test_agree. apply (host_agree_e Bs Bn rs0 rn0); auto. }
        destruct (S Ok (Hn_b Hn) (HLs_tail _ _ _ _ HL) rs0 rn0 Hr) as [SF SB]. split.
        -- intros rs [r1 [[-> Hte] Hk]]. destruct (SF rs Hk) as [rn [Hk' [Hrel HGt]]].
           exists rn. split; auto. split; auto. apply HGs_cons; auto. intros f Ef _. inversion Ef; subst. congruence.
        -- intros HGall rn Hk. destruct (SB (HGs_tail _ _ _ _ HGall) rn Hk) as [rs [Hk' Hrel]].
           exists rs. split; auto. exists rs0. split; [|exact Hk']. split; auto. rewrite Ht.
           apply (HGall 0 e eq_refl). rewrite Nat.add_0_r. exact Hin.
      * (* hoisted let *)
        nbn E u G. apply nguard_ok in G. destruct (IH _ _ _ _ _ _ _ _ _ E) as [X S]. split; [exact X|].
        intros Ok Hn HL rs0 rn0 Hr.
        assert (Hfv : incl (rust_fv H e) R) by (intros z Hz; apply Hn; simpl; apply in_or_app; left; apply in_or_app; auto).
        destruct (HL 0 x e eq_refl ltac:(rewrite Nat.add_0_r; exact Hin)) as [Hc HxK].
        rewrite sbinders_let in S.
        split.
        -- intros rs [r1 [[v [Ev ->]] Hk]].
           assert (Hr1 := rel_hoist Bs Bn rs0 rn0 x e v Hr Hfv G Hc HxK Ev).
           destruct (proj1 (S Ok (Hn_b Hn) (HLs_tail _ _ _ _ HL) _ _ Hr1) rs Hk) as [rn [Hk' [Hrel HGt]]].
           exists rn. split; auto. split; auto. apply HGs_cons; auto. intros f Ef. discriminate.
        -- intros HGall rn Hk. destruct Hc as [w [Ew Ev]].
           assert (Ev' : rust_value H e (env hs rs0) = Some w).
           { rewrite <- (value_agree e _ _ (host_agree_e Bs Bn rs0 rn0 e Hr Hfv G)). exact Ev. }
           assert (Hr1 := rel_hoist Bs Bn rs0 rn0 x e w Hr Hfv G (ex_intro _ w (conj Ew Ev)) HxK Ev').
           destruct (proj2 (S Ok (Hn_b Hn) (HLs_tail _ _ _ _ HL) _ _ Hr1) (HGs_tail _ _ _ _ HGall) rn Hk)
             as [rs [Hk' Hrel]].
           exists rs. split; auto. exists (sbind_opt x rs0 w). split; auto. exists w. auto.
    + nbn E u G. nbn E r1 E1. nbn E r2 E2. destruct r2 as [[[out2 st2] Bs2] Bn2]. destruct r1 as [out1 st1].
      inversion E; subst. simpl in *.
      destruct (n_item_ok cx ER EK i logical false Bs Bn st clause out1 st1 E1) as [X1 S1].
      destruct (IH _ _ _ _ _ _ _ _ _ E2) as [X2 S2].
      split; [eapply caps_ext_trans; eauto|]. intros Ok Hn HL rs0 rn0 Hr.
      assert (Si : sim i out1 Bs Bn) by (apply S1; [eapply CapsOK_mono; eauto|apply Hn_i; exact Hn]).
      assert (HGh : forall e, i = SIf e -> In index hoisted -> False).
      { intros e -> Hin. assert (C : existsb (Nat.eqb index) hoisted = true)
          by (apply existsb_exists; exists index; split; [exact Hin|apply Nat.eqb_refl]). congruence. }
      split.
      * intros rs [r1 [H1 H2]]. destruct (proj1 (Si _ _ Hr) r1 H1) as [rn1 [K1 R1]].
        destruct (proj1 (S2 Ok (Hn_b Hn) (HLs_tail _ _ _ _ HL) _ _ R1) rs H2) as [rn [K2 [R2 HGt]]].
        exists rn. split; [apply kleisli_app; exists rn1; auto|]. split; auto.
        apply HGs_cons; auto. intros e Ei Hin. exfalso. exact (HGh e Ei Hin).
      * intros HGall rn Hk. apply kleisli_app in Hk as [rn1 [K1 K2]].
        destruct (proj2 (Si _ _ Hr) rn1 K1) as [r1 [H1 R1]].
        destruct (proj2 (S2 Ok (Hn_b Hn) (HLs_tail _ _ _ _ HL) _ _ R1) (HGs_tail _ _ _ _ HGall) rn K2) as [rs [H2 R2]].
        exists rs. split; auto. exists r1. auto.
Qed.

(** *** The head *)

Lemma head_expr_value a s : is_agg a = false -> shead_value H hs s a = rust_value H (head_expr rvar a) (env hs s).
Proof. destruct a; simpl; [rewrite Hrvar| |discriminate]; reflexivity. Qed.

Definition nv (rn : row V) (x : string) : option V :=
  match lookup rn x with Some v => Some v | None => lookup hf x end.

Lemma mapM_cons {A B} (f : A -> option B) a l t :
  mapM f (a :: l) = Some t <-> exists v ts, f a = Some v /\ mapM f l = Some ts /\ t = v :: ts.
Proof.
  simpl. split.
  - intros E. apply bind_some in E as [v [Ev E]]. apply bind_some in E as [ts [Ets E]].
    inversion E; subst. eauto.
  - intros [v [ts [Ev [Ets ->]]]]. rewrite Ev. simpl. rewrite Ets. reflexivity.
Qed.

Lemma n_head_ok cx logical captured : c_R cx = R -> c_K cx = K ->
  forall Bs Bnb rs rnb, Rel Bs Bnb rs rnb ->
  forall hd Bn N len names lets caps N',
  n_head H rvar cx logical captured Bs Bn N len hd = NOk (names, lets, caps, N') ->
  incl (flat_map (shead_names H) (map snd hd)) R ->
  (forall k e, In (CapLet k e) caps -> capsem H hf k e) ->
  forall rnc, (forall y, In y R -> lookup rnc y = lookup rnb y) -> (forall y, lookup rnc y <> None -> In y Bn) ->
  (forall rn', CQ.kleisli IDen lets rnc rn' -> forall y, In y R \/ In y Bn -> lookup rn' y = lookup rnc y) /\
  (forall t, mapM (shead_value H hs rs) (map snd hd) = Some t ->
     exists rn', CQ.kleisli IDen lets rnc rn' /\ output hf names rn' = Some t) /\
  (forall rn' t, CQ.kleisli IDen lets rnc rn' -> output hf names rn' = Some t ->
     mapM (shead_value H hs rs) (map snd hd) = Some t).
Proof.
  intros ER EK Bs Bnb rs rnb Hr. unfold output. induction hd as [|[pos a] hd IH];
    intros Bn N len names lets caps N' E Hn Hc rnc Hrc Hdom; cbn [n_head] in E.
  - inversion E; subst. split; [intros rn' -> y _; reflexivity|]. split.
    + intros t Et. simpl in Et. inversion Et; subst. exists rnc. split; reflexivity.
    + intros rn' t -> Et. simpl in Et. inversion Et; subst. reflexivity.
  - rewrite ?ER, ?EK in E. cbn [map snd fst] in *.
    assert (Hna : is_agg a = false) by (destruct a; [reflexivity|reflexivity|discriminate E]).
    assert (Hn' : incl (flat_map (shead_names H) (map snd hd)) R) by (intros z Hz; apply Hn; simpl; apply in_or_app; auto).
    assert (Hfv : incl (rust_fv H (head_expr rvar a)) R).
    { intros z Hz. apply Hn. simpl. apply in_or_app. left. destruct a; simpl in *; [rewrite Hrvar_fv in Hz| |discriminate]; auto. }
    assert (Envc : forall y, In y R -> env hf rnc y = env hf rnb y) by (intros y Hy; unfold env; rewrite Hrc; auto).
    set (e := head_expr rvar a).
    assert (KeyCase : forall k N1,
      negb (mem k R) && negb (mem k Bn) = true ->
      (if disjointb (rust_fv H e) logical then
         nbind (nguard (hostb Bs K (rust_fv H e)) "closed head operand scope")
           (fun _ => nbind (n_head H rvar cx logical captured Bs (Bn ++ [k]) N1 len hd)
              (fun r => let '(names, lets, caps, N') := r in NOk (k :: names, lets, CapLet k e :: caps, N')))
       else
         nbind (nguard (validb Bs K (rust_fv H e)) "head operand scope")
           (fun _ => nbind (n_head H rvar cx logical captured Bs (Bn ++ [k]) N1 len hd)
              (fun r => let '(names, lets, caps, N') := r in NOk (k :: names, CQ.Let k e :: lets, caps, N'))))
        = NOk (names, lets, caps, N') ->
      (forall rn', CQ.kleisli IDen lets rnc rn' -> forall y, In y R \/ In y Bn -> lookup rn' y = lookup rnc y) /\
      (forall t, mapM (shead_value H hs rs) (a :: map snd hd) = Some t ->
         exists rn', CQ.kleisli IDen lets rnc rn' /\ output hf names rn' = Some t) /\
      (forall rn' t, CQ.kleisli IDen lets rnc rn' -> output hf names rn' = Some t ->
         mapM (shead_value H hs rs) (a :: map snd hd) = Some t)).
    { intros k N1 G E2. unfold output. apply andb_true_iff in G as [Gr Gb]. apply negb_true_iff, mem_false in Gr, Gb.
      assert (Hkc : lookup rnc k = None) by (destruct (lookup rnc k) eqn:Ek; auto; exfalso; apply Gb; apply Hdom; congruence).
      destruct (disjointb (rust_fv H e) logical).
      - nbn E2 u Gh. apply nguard_ok in Gh. nbn E2 r Er. destruct r as [[[names' lets'] caps'] N2].
        injection E2 as En El Ec EN. subst names caps N' lets'.
        assert (Hc' : forall k' f, In (CapLet k' f) caps' -> capsem H hf k' f) by (intros k' f Hin; apply Hc; right; exact Hin).
        destruct (Hc k e (or_introl eq_refl)) as [w [Ew Ev]].
        assert (Ev' : shead_value H hs rs a = Some w).
        { rewrite (head_expr_value _ _ Hna). fold e. rewrite <- (value_agree e _ _ (host_agree_e Bs Bnb rs rnb e Hr Hfv Gh)). exact Ev. }
        assert (Hdom' : forall y, lookup rnc y <> None -> In y (Bn ++ [k])) by (intros y Hy; apply in_or_app; auto).
        destruct (IH _ _ _ _ _ _ _ Er Hn' Hc' rnc Hrc Hdom') as [P [F B]].
        assert (Vk : forall rn', CQ.kleisli IDen lets rnc rn' -> nv rn' k = Some w).
        { intros rn' Hk. unfold nv. rewrite (P rn' Hk k (or_intror (in_or_app Bn [k] k (or_intror (or_introl eq_refl))))), Hkc. exact Ew. }
        split; [|split].
        + intros rn' Hk y Hy. apply (P rn' Hk). destruct Hy; [left; auto|right; apply in_or_app; auto].
        + intros t Et. apply mapM_cons in Et as [v [ts [Ev1 [Ets ->]]]]. rewrite Ev' in Ev1. inversion Ev1; subst.
          destruct (F ts Ets) as [rn' [Hk Ho]]. exists rn'. split; auto. apply mapM_cons. exists v, ts.
          split; [cbv beta; pose proof (Vk rn' Hk) as Vk'; unfold nv in Vk'; exact Vk'|auto].
        + intros rn' t Hk Ho. apply mapM_cons in Ho as [v [ts [Ev1 [Ets ->]]]].
          change ((fun x => match lookup rn' x with Some v => Some v | None => lookup hf x end) k = Some v) in Ev1.
          pose proof (Vk rn' Hk) as Vk'. unfold nv in Vk'. cbv beta in Ev1. rewrite Vk' in Ev1. inversion Ev1; subst.
          apply mapM_cons. exists v, ts. split; auto. split; [apply (B rn' ts Hk Ets)|reflexivity].
      - nbn E2 u Gv. apply nguard_ok in Gv. nbn E2 r Er. destruct r as [[[names' lets'] caps'] N2].
        injection E2 as En El Ec EN. subst names lets caps' N'.
        assert (Hagree : rust_value H e (env hf rnc) = shead_value H hs rs a).
        { rewrite (head_expr_value _ _ Hna). fold e. apply value_agree. intros y Hy. rewrite (Envc y (Hfv y Hy)).
          apply (env_agree Bs Bnb); auto. rewrite validb_spec in Gv. auto. }
        split; [|split].
        + intros rn' Hk y Hy. cbn [CQ.kleisli] in Hk. destruct Hk as [r1 [[w [Ew ->]] Hk]].
          assert (Hrc1 : forall y, In y R -> lookup (update rnc k w) y = lookup rnb y).
          { intros z Hz. rewrite NF.lookup_update. destruct (String.eqb z k) eqn:Ez; [apply String.eqb_eq in Ez; subst; contradiction|auto]. }
          assert (Hdom1 : forall y, lookup (update rnc k w) y <> None -> In y (Bn ++ [k])).
          { intros z Hz. rewrite NF.lookup_update in Hz. apply in_or_app. destruct (String.eqb z k) eqn:Ez.
            - apply String.eqb_eq in Ez. subst. right. left. reflexivity.
            - left. apply Hdom. exact Hz. }
          destruct (IH _ _ _ _ _ _ _ Er Hn' (fun k' f Hin => Hc k' f Hin) _ Hrc1 Hdom1) as [P _].
          rewrite (P rn' Hk y) by (destruct Hy; [left; auto|right; apply in_or_app; auto]).
          rewrite NF.lookup_update. destruct (String.eqb y k) eqn:Ey; auto.
          apply String.eqb_eq in Ey. subst. destruct Hy; contradiction.
        + intros t Et. apply mapM_cons in Et as [v [ts [Ev1 [Ets ->]]]]. rewrite <- Hagree in Ev1.
          assert (Hrc1 : forall y, In y R -> lookup (update rnc k v) y = lookup rnb y).
          { intros z Hz. rewrite NF.lookup_update. destruct (String.eqb z k) eqn:Ez; [apply String.eqb_eq in Ez; subst; contradiction|auto]. }
          assert (Hdom1 : forall y, lookup (update rnc k v) y <> None -> In y (Bn ++ [k])).
          { intros z Hz. rewrite NF.lookup_update in Hz. apply in_or_app. destruct (String.eqb z k) eqn:Ez.
            - apply String.eqb_eq in Ez. subst. right. left. reflexivity.
            - left. apply Hdom. exact Hz. }
          destruct (IH _ _ _ _ _ _ _ Er Hn' (fun k' f Hin => Hc k' f Hin) _ Hrc1 Hdom1) as [P [F _]].
          destruct (F ts Ets) as [rn' [Hk Ho]]. exists rn'. split.
          * cbn [CQ.kleisli]. exists (update rnc k v). split; [cbn [CQ.item_den]; exists v; auto|exact Hk].
          * apply mapM_cons. exists v, ts. split; [|auto]. unfold nv.
            change (match lookup rn' k with Some v => Some v | None => lookup hf k end = Some v).
            rewrite (P rn' Hk k (or_intror (in_or_app Bn [k] k (or_intror (or_introl eq_refl))))).
            rewrite NF.lookup_update, String.eqb_refl. reflexivity.
        + intros rn' t Hk Ho. cbn [CQ.kleisli] in Hk. destruct Hk as [r1 [[w [Ew ->]] Hk]].
          assert (Hrc1 : forall y, In y R -> lookup (update rnc k w) y = lookup rnb y).
          { intros z Hz. rewrite NF.lookup_update. destruct (String.eqb z k) eqn:Ez; [apply String.eqb_eq in Ez; subst; contradiction|auto]. }
          assert (Hdom1 : forall y, lookup (update rnc k w) y <> None -> In y (Bn ++ [k])).
          { intros z Hz. rewrite NF.lookup_update in Hz. apply in_or_app. destruct (String.eqb z k) eqn:Ez.
            - apply String.eqb_eq in Ez. subst. right. left. reflexivity.
            - left. apply Hdom. exact Hz. }
          destruct (IH _ _ _ _ _ _ _ Er Hn' (fun k' f Hin => Hc k' f Hin) _ Hrc1 Hdom1) as [P [_ B]].
          apply mapM_cons in Ho as [v [ts [Ev1 [Ets ->]]]].
          change (match lookup rn' k with Some v => Some v | None => lookup hf k end = Some v) in Ev1.
          rewrite (P rn' Hk k (or_intror (in_or_app Bn [k] k (or_intror (or_introl eq_refl))))) in Ev1.
          rewrite NF.lookup_update, String.eqb_refl in Ev1. inversion Ev1; subst.
          apply mapM_cons. exists v, ts. split; [rewrite <- Hagree; exact Ew|]. split; [apply (B rn' ts Hk Ets)|reflexivity]. }
    destruct a as [x|f|ka oa]; [| |discriminate Hna].
    + destruct (head_keep Bs K captured (SHName x)) eqn:Hk.
      * nbn E u G. apply nguard_ok in G. nbn E r Er. destruct r as [[[names' lets'] caps'] N2].
        injection E as En El Ec EN. subst names lets' caps' N'.
        destruct (IH _ _ _ _ _ _ _ Er Hn' Hc rnc Hrc Hdom) as [P [F B]].
        assert (Hx : In x R) by (apply Hn; left; reflexivity).
        assert (Vx : forall rn', CQ.kleisli IDen lets rnc rn' -> nv rn' x = env hs rs x).
        { intros rn' Hk'. unfold nv. rewrite (P rn' Hk' x (or_introl Hx)).
          change (env hf rnc x = env hs rs x). rewrite (Envc x Hx). apply (env_agree Bs Bnb); auto.
          rewrite validb_spec in G. apply G. left. reflexivity. }
        split; [exact P|split].
        -- intros t Et. apply mapM_cons in Et as [v [ts [Ev1 [Ets ->]]]].
           destruct (F ts Ets) as [rn' [Hk' Ho]]. exists rn'. split; auto. apply mapM_cons. exists v, ts.
           split; [cbv beta; pose proof (Vx rn' Hk') as Vx'; unfold nv in Vx'; rewrite Vx'; exact Ev1|auto].
        -- intros rn' t Hk' Ho. apply mapM_cons in Ho as [v [ts [Ev1 [Ets ->]]]].
           pose proof (Vx rn' Hk') as Vx'. unfold nv in Vx'. cbv beta in Ev1. rewrite Vx' in Ev1.
           apply mapM_cons. exists v, ts. split; [exact Ev1|]. split; [apply (B rn' ts Hk' Ets)|reflexivity].
      * nbn E kN Ef. nbn E u G. destruct kN as [k N1]. simpl in *. apply (KeyCase k N1 (nguard_ok _ _ _ G) E).
    + nbn E kN Ef. nbn E u G. destruct kN as [k N1]. simpl in *. apply (KeyCase k N1 (nguard_ok _ _ _ G) E).
Qed.

End Sound.

(** ** The main theorem *)

Lemma hoisted_caps_in {V Rust} (body : list (sitem V Rust)) ps hc :
  hoisted_caps body ps = NOk hc ->
  forall p i, In p ps -> nth_error body p = Some i -> exists c, hoist_capture i = Some c /\ In c hc.
Proof.
  revert hc. induction ps as [|q ps IH]; intros hc E p i Hp Hi; [destruct Hp|]. simpl in E.
  destruct (nth_error body q) as [j|] eqn:Ej; [|discriminate].
  destruct (hoist_capture j) as [c|] eqn:Ec; [|discriminate].
  nbn E cs Ecs. inversion E; subst. destruct Hp as [->|Hp].
  - rewrite Ej in Hi. inversion Hi; subst. exists c. split; auto. left. reflexivity.
  - destruct (IH cs Ecs p i Hp Hi) as [c' [Hc' Hin]]. exists c'. split; auto. right. exact Hin.
Qed.

Lemma hoisted_caps_guard {V Rust} (body : list (sitem V Rust)) ps hc e :
  hoisted_caps body ps = NOk hc -> In (CapGuard e) hc -> exists p, In p ps /\ nth_error body p = Some (SIf e).
Proof.
  revert hc. induction ps as [|q ps IH]; intros hc E Hin; simpl in E.
  - inversion E; subst. destruct Hin.
  - destruct (nth_error body q) as [j|] eqn:Ej; [|discriminate].
    destruct (hoist_capture j) as [c|] eqn:Ec; [|discriminate].
    nbn E cs Ecs. inversion E; subst. destruct Hin as [Hc|Hin].
    + subst c. exists q. split; [left; reflexivity|]. rewrite Ej.
      destruct j; simpl in Ec; inversion Ec; reflexivity.
    + destruct (IH cs Ecs Hin) as [p [Hp Hj]]. exists p. split; [right|]; auto.
Qed.

Lemma insert_cap_in {V Rust} (c : nat * capture V Rust) l x : In x (insert_cap c l) <-> c = x \/ In x l.
Proof.
  induction l as [|d l IH]; simpl; [tauto|]. destruct (Nat.leb (fst c) (fst d)); simpl; [tauto|].
  rewrite IH. tauto.
Qed.

Lemma sort_caps_in {V Rust} (l : list (nat * capture V Rust)) n c : In (n, c) l -> In c (sort_caps l).
Proof.
  intros Hin. unfold sort_caps. apply in_map_iff. exists (n, c). split; auto.
  induction l as [|d l IH]; [destruct Hin|]. simpl. apply insert_cap_in.
  destruct Hin as [Hd|Hin]; [left; exact Hd|right; auto].
Qed.

Section Main.
Context {V Rust : Type} (H : Host V Rust) (rvar : string -> Rust) (to_bool : V -> option bool).
Hypothesis Hfvp : FreeVariablePreservation H.
Hypothesis Hrvar : forall x s, rust_value H (rvar x) s = s x.
Hypothesis Hrvar_fv : forall x, rust_fv H (rvar x) = [x].
Hypothesis Htest : forall e s, rust_test H e s = bind (rust_value H e s) to_bool.

Lemma normalize_with_decls sp hd burn q : normalize_with H rvar sp hd burn = NOk q -> CQ.decls q = sinputs sp.
Proof.
  unfold normalize_with. intros E. nbn E hc Ehc. nbn E u1 G1. nbn E r Etop. destruct r as [[[items st] Bs] Bn].
  nbn E u0 G0. nbn E N1 EN1.
  nbn E rh Ehead. destruct rh as [[[names lets] hcaps] N']. nbn E u2 G2. nbn E u3 G3. nbn E u4 G4. nbn E u5 G5.
  inversion E. reflexivity.
Qed.

(** The normal form's captures are the authored ones, then the generated ones. *)
Lemma normalize_with_caps sp hd burn q : normalize_with H rvar sp hd burn = NOk q ->
  exists rest, CQ.captures (CQ.query_of q) = (scaptures (squery_of sp) ++ rest)%list.
Proof.
  unfold normalize_with. intros E. nbn E hc Ehc. nbn E u1 G1. nbn E r Etop. destruct r as [[[items st] Bs] Bn].
  nbn E u0 G0. nbn E N1 EN1.
  nbn E rh Ehead. destruct rh as [[[names lets] hcaps] N']. nbn E u2 G2. nbn E u3 G3. nbn E u4 G4. nbn E u5 G5.
  inversion E. eexists. reflexivity.
Qed.

Lemma normalize_decls sp q : normalize H rvar sp = NOk q -> CQ.decls q = sinputs sp.
Proof.
  unfold normalize. destruct (sgrouped (shead (squery_of sp))); [discriminate|]. apply normalize_with_decls.
Qed.

(** [normalize_sound]: when the host-once captures of the normal form
    evaluate (no Rust panic: the totality premise, denotation.tex:101-104),
    the normal form and the surface program have the same answers. *)
Theorem normalize_with_sound sp hd burn q :
  normalize_with H rvar sp hd burn = NOk q ->
  forall db params, (exists hf g, captures_eval H params (CQ.captures (CQ.query_of q)) = Some (hf, g)) ->
  forall t, CQ.answers_den H db q params t <-> sanswers_plain_den H db (with_head sp (map snd hd)) params t.
Proof.
  unfold normalize_with. intros E db params [hf [g Ecap]] t.
  set (qs := squery_of sp) in *. set (body := sbody qs) in *. set (R := squery_names H qs) in *.
  set (positions := capture_positions H body) in *.
  nbn E hc Ehc.
  set (K := flat_map cap_binder (filter (fun c => match c with CapLet x _ => negb (String.eqb x "_") | _ => false end) hc)) in *.
  set (logical := flat_map sbinders (map snd (filter (fun p => negb (existsb (Nat.eqb (fst p)) positions))
                              (combine (seq 0 (List.length body)) body)))) in *.
  set (N0 := R ++ decl_names (sdecls sp) ++ [shead_rel qs]) in *.
  set (cx := Ctx (sinputs sp) R K N0 logical) in *.
  nbn E u1 G1. apply nguard_ok, andb_true_iff in G1 as [G1a G1b].
  apply negb_true_iff, mem_false in G1a. rewrite forallb_forall in G1b.
  assert (HKR : forall x, In x K -> In x R) by (intros x Hx; apply mem_In; apply G1b; exact Hx).
  nbn E r Etop. destruct r as [[[items st] Bs] Bn].
  nbn E u0 G0. apply nguard_ok in G0. rewrite forallb_forall in G0. nbn E N1 EN1.
  nbn E rh Ehead. destruct rh as [[[names lets] hcaps] N'].
  set (rest := hc ++ sort_caps (t_caps st) ++ hcaps) in *.
  nbn E u2 G2. apply nguard_ok, nodupb_NoDup in G2.
  nbn E u3 G3. apply nguard_ok in G3.
  nbn E u4 G4. apply nguard_ok in G4. rewrite forallb_forall in G4.
  nbn E u5 G5. apply nguard_ok in G5. rewrite forallb_forall in G5.
  inversion E; subst q. clear E. cbn [CQ.captures CQ.query_of] in Ecap.
  rewrite captures_eval_app in Ecap.
  destruct (captures_eval H params (scaptures qs)) as [[hs gs]|] eqn:Es; [|discriminate].
  destruct (captures_eval H hs rest) as [[hf' gr]|] eqn:Er; [|discriminate].
  inversion Ecap; subst hf' g. clear Ecap.
  assert (NdR : NoDup (flat_map cap_binder rest))
    by (unfold rest in *; rewrite flat_map_app in G2; apply NoDup_app_remove_l in G2; exact G2).
  assert (ClR : caps_closedb H rest = true) by (apply (caps_closedb_app H (scaptures qs)); exact G3).
  destruct (caps_fix H Hfvp rest hs hf gr NdR ClR Er) as [CA [CB CC]].
  assert (HH : forall x, In x R -> ~ In x K -> lookup hf x = lookup hs x).
  { intros x Hx Hk. apply CC. intros Hb. specialize (G4 x Hb).
    apply orb_true_iff in G4 as [G4|G4]; [apply orb_true_iff in G4 as [G4|G4]|].
    - apply mem_In in G4. contradiction.
    - apply String.eqb_eq in G4. subst x. contradiction.
    - apply negb_true_iff, mem_false in G4. contradiction. }
  assert (Hrest : forall c, In c rest -> forall x e, c = CapLet x e -> capsem H hf x e)
    by (intros c Hc x e ->; apply CA; exact Hc).
  assert (Ok : CapsOK H hf st).
  { intros n c e Hin. apply (Hrest (CapLet c e)); auto. unfold rest. apply in_or_app. right. apply in_or_app.
    left. eapply sort_caps_in. exact Hin. }
  assert (HL : HLs H K hf positions body 0).
  { intros j x e Hj Hin. simpl in Hin.
    destruct (hoisted_caps_in body positions hc Ehc j (SLet x e) Hin Hj) as [c [Ec Hc]].
    simpl in Ec. inversion Ec; subst c. split.
    - apply (Hrest (CapLet (binder_name x) e)); auto. unfold rest. apply in_or_app. auto.
    - intros y ->. unfold K. apply in_flat_map. exists (CapLet y e). split; [|left; reflexivity].
      apply filter_In. split; auto. apply negb_true_iff. destruct (String.eqb y "_") eqn:Ey; auto.
      apply String.eqb_eq in Ey. subst y. exfalso. apply G1a.
      unfold R, squery_names. apply in_or_app. left. apply in_flat_map. exists (SLet (Some "_"%string) e).
      split; [eapply nth_error_In; exact Hj|]. simpl. left. reflexivity. }
  assert (HnB : incl (flat_map (sitem_names H) body) R) by (intros z Hz; unfold R, squery_names; apply in_or_app; auto).
  assert (HnH : incl (flat_map (shead_names H) (map snd hd)) R)
    by (intros z Hz; apply mem_In; apply G0; exact Hz).
  assert (Rel0 : Rel R K hf [] [] [] []).
  { constructor; try (intros x; simpl; split; [intros []|intros C; exfalso; apply C; reflexivity]).
    - intros; reflexivity.
    - intros x _ [].
    - intros x _ []. }
  destruct (n_top_ok H rvar to_bool Hfvp Hrvar Htest db R K hs hf HKR HH G1a cx logical positions eq_refl eq_refl
              body 0 [] [] (TS N0 0 0 []) 0 items st Bs Bn Etop) as [_ St].
  destruct (St Ok HnB HL [] [] Rel0) as [TF TB]. clear St.
  assert (Hcaps : forall k e, In (CapLet k e) hcaps -> capsem H hf k e).
  { intros k e Hin. apply (Hrest (CapLet k e)); auto. unfold rest. apply in_or_app. right. apply in_or_app. auto. }
  assert (HG : gr = true <-> HGs H hf positions body 0).
  { rewrite CB. split.
    - intros Hall j e Hj Hin. simpl in Hin.
      destruct (hoisted_caps_in body positions hc Ehc j (SIf e) Hin Hj) as [c [Ec Hc]].
      simpl in Ec. inversion Ec; subst c. apply Hall. unfold rest. apply in_or_app. auto.
    - intros Hgs e Hin. unfold rest in Hin. apply in_app_or in Hin as [Hin|Hin].
      + destruct (hoisted_caps_guard body positions hc e Ehc Hin) as [p [Hp Hj]].
        apply (Hgs p e Hj). simpl. exact Hp.
      + specialize (G5 _ Hin). discriminate. }
  unfold CQ.answers_den, sanswers_plain_den, with_head. cbn [CQ.captures CQ.query_of CQ.body CQ.head squery_of shead sbody scaptures].
  fold qs. fold body.
  split.
  - intros [h [Eh [rho [Hb Ho]]]]. rewrite captures_eval_app, Es, Er in Eh. injection Eh as Eh1 Eg. subst h.
    apply andb_true_iff in Eg as [Egs Hgr]. subst gs. exists hs. split; [exact Es|].
    unfold CQ.body_den in Hb. apply kleisli_app in Hb as [rn [Hi Hl]].
    destruct (TB (proj1 HG Hgr) rn Hi) as [rs [Hk Hrel]].
    exists rs. split; [exact Hk|].
    assert (Hdom : forall y, lookup rn y <> None -> In y Bn) by (intros y Hy; apply (r_dom_n _ _ _ _ _ _ _ Hrel); exact Hy).
    destruct (n_head_ok H rvar Hfvp Hrvar Hrvar_fv db R K hs hf HH cx logical _ eq_refl eq_refl Bs Bn rs rn Hrel
                hd Bn _ _ names lets hcaps N' Ehead HnH Hcaps rn (fun _ _ => eq_refl) Hdom) as [_ [_ HB]].
    exact (HB rho t Hl Ho).
  - intros [h [Eh [rs [Hk Ho]]]]. rewrite Es in Eh. injection Eh as Eh1 Eg. subst h gs.
    destruct (TF rs Hk) as [rn [Hi [Hrel Hgs]]].
    assert (Hdom : forall y, lookup rn y <> None -> In y Bn) by (intros y Hy; apply (r_dom_n _ _ _ _ _ _ _ Hrel); exact Hy).
    destruct (n_head_ok H rvar Hfvp Hrvar Hrvar_fv db R K hs hf HH cx logical _ eq_refl eq_refl Bs Bn rs rn Hrel
                hd Bn _ _ names lets hcaps N' Ehead HnH Hcaps rn (fun _ _ => eq_refl) Hdom) as [_ [HF _]].
    destruct (HF t Ho) as [rho [Hl Hout]].
    exists hf. split.
    + rewrite captures_eval_app, Es, Er. simpl. rewrite (proj2 HG Hgs). reflexivity.
    + exists rho. split; [|exact Hout]. unfold CQ.body_den. apply kleisli_app. exists rn. auto.
Qed.

Lemma map_snd_combine_seq {A} (l : list A) n : map snd (combine (seq n (List.length l)) l) = l.
Proof. revert n. induction l as [|a l IH]; intros n; simpl; [reflexivity|]. f_equal. apply IH. Qed.

(** [normalize_sound]: when the host-once captures of the normal form
    evaluate (no Rust panic: the totality premise, denotation.tex:101-104),
    the normal form and the surface program have the same answers. *)
Theorem normalize_sound sp q :
  normalize H rvar sp = NOk q ->
  forall db params, (exists hf g, captures_eval H params (CQ.captures (CQ.query_of q)) = Some (hf, g)) ->
  forall t, CQ.answers_den H db q params t <-> sanswers_den H db sp params t.
Proof.
  unfold normalize. destruct (sgrouped (shead (squery_of sp))) eqn:Eg; [discriminate|].
  intros E db params Hc t. rewrite (sanswers_den_plain H db sp params t Eg).
  rewrite (normalize_with_sound _ _ _ _ E db params Hc t), map_snd_combine_seq.
  destruct sp as [ds [r hd' b cs] dm]. reflexivity.
Qed.

Lemma caps_lets_gate h0 cs h g :
  forallb (is_caplet (V:=V) (Rust:=Rust)) cs = true -> captures_eval H h0 cs = Some (h, g) -> g = true.
Proof.
  revert h0. induction cs as [|[x e|e] cs IH]; simpl; intros h0 F E.
  - inversion E. reflexivity.
  - apply bind_some in E as [v [_ E]]. exact (IH _ F E).
  - discriminate.
Qed.

Lemma normalize_g_decls sp q kp gh : normalize_g H rvar sp = NOk (q, kp, gh) -> CQ.decls q = sinputs sp.
Proof.
  unfold normalize_g. destruct (sgroup (squery_of sp)) as [[[cols kp'] gh']|]; [|discriminate].
  intros E. nbn E u0 G0. nbn E q' Enw. nbn E u1 G1. inversion E; subst. exact (normalize_with_decls _ _ _ _ Enw).
Qed.

(** [normalize_g_sound]: a grouped head.  The normal form [q] has the tuple
    columns as its head; its grouped answers are those of the surface
    program. *)
Theorem normalize_g_sound sp q kp gh :
  normalize_g H rvar sp = NOk (q, kp, gh) ->
  forall db params, (exists hf g, captures_eval H params (CQ.captures (CQ.query_of q)) = Some (hf, g)) ->
  forall t, ((exists h, captures_eval H params (CQ.captures (CQ.query_of q)) = Some (h, true)) /\
             ganswers H (CQ.answers_den H db q params) kp gh t)
            <-> sanswers_den H db sp params t.
Proof.
  unfold normalize_g. destruct (sgroup (squery_of sp)) as [[[cols kp'] gh']|] eqn:Eg; [|discriminate].
  intros E db params Hc t. nbn E u0 G0. apply nguard_ok in G0.
  nbn E q' Enw. nbn E u1 G1. apply nguard_ok in G1. inversion E; subst q' kp' gh'. clear E.
  assert (Hin : forall u, CQ.answers_den H db q params u <->
                     sanswers_plain_den H db (with_head sp (map snd cols)) params u)
    by (intros u; exact (normalize_with_sound _ _ _ _ Enw db params Hc u)).
  destruct (normalize_with_caps _ _ _ _ Enw) as [rest Er].
  unfold sanswers_den. cbv zeta. rewrite G0, Eg. rewrite (ganswers_ext _ _ _ _ _ _ Hin).
  destruct Hc as [hf [g Ecap]]. rewrite Er, captures_eval_app in Ecap.
  destruct (captures_eval H params (scaptures (squery_of sp))) as [[h1 g1]|] eqn:E1; [|discriminate].
  destruct (captures_eval H h1 rest) as [[h2 g2]|] eqn:E2; [|discriminate]. injection Ecap as <- <-.
  split; intros [Hg Ha]; split; auto.
  - destruct Hg as [h Eh]. rewrite Er, captures_eval_app, E1, E2 in Eh. injection Eh as _ Eg1.
    apply andb_true_iff in Eg1 as [-> _]. eauto.
  - destruct Hg as [h Eh]. injection Eh as _ Eg1. subst g1.
    destruct kp as [|k kp].
    + rewrite Er in G1. rewrite skipn_app, skipn_all, Nat.sub_diag in G1. simpl in G1.
      exists h2. rewrite Er, captures_eval_app, E1, E2. rewrite (caps_lets_gate _ _ _ _ G1 E2). reflexivity.
    + destruct (ganswers_member _ _ _ _ _ Ha ltac:(discriminate)) as [u Hu].
      apply Hin in Hu. destruct Hu as [hq [Ehq _]]. exists hq. exact Ehq.
Qed.

End Main.
