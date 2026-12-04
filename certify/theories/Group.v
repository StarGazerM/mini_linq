(** * Grouped heads: the meaning of [group] and of aggregate head columns

    Spec (there is no tex rule; the written meaning is in the crate docs and
    rules.tsv, RA-Group):
    - languages/cq-lang-cq/src/lib.rs:13-19: a single rule head may use
      [count()], [sum(e)], [min(e)], [max(e)]; the other head variables are
      ordered group keys; "The valuation retains every named body binder, not
      anonymous witnesses.  All folds consume that same DISTINCT valuation
      set."
    - languages/cq-syntax/src/algebra.rs:31-32: "Group a set of complete named
      valuations; aggregate arguments retain multiplicity across distinct
      valuations.  An empty global group has one row."; keys and aggregate
      arguments name input columns or host captures, "a capture is one value
      shared by every valuation" (algebra.rs:126-129).
    - languages/cq-lang-ra/src/lib.rs:47-49, 275-286 (RA-Group): the output
      heading is the keys plus the fold results; capture keys are not
      columns.
    - The realisation (passes/cq-physical-realization/src/operators.rs:6-160)
      folds each canonical valuation once; [count] is [0usize] plus one per
      valuation, [sum] starts from [T::default()] and adds with [+=], [min] /
      [max] keep [Option<T>]; with an empty written key list it emits exactly
      one row ([once], operators.rs:137-144), otherwise one row per key value
      that occurs (a key list of captures only included: no row on empty
      input, as EXT-ConstantGroup says for the extension, composition.tex:
      386-392).

    Two readings of one meaning:
    - [ganswers]: over a SET of tuples (the distinct valuations, one column
      per valuation name), keys and aggregate arguments by column position.
      This is the meaning of a grouped CQ head (surface and CQ_NF).
    - [group_den]: the RA′ / Physical [group] operator over a set of rows (a
      named relation), keys and arguments read in the lexical environment
      [env h] (the row, then the host names: a capture key or argument is one
      host value).  Rows are compared by [row_same] (equal [lookup]), the
      identity of a valuation.

    [group_bridge] proves the two equal when the rows have a heading inside
    the tuple columns.  [ginterp] is an executable [ganswers], proved equal
    to it ([ginterp_sound]). *)

From Stdlib Require Import List String Bool Arith Permutation Lia.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational.

Inductive agg_kind : Type := ACount | ASum | AMin | AMax.

Definition agg_kind_eqb (a b : agg_kind) : bool :=
  match a, b with
  | ACount, ACount | ASum, ASum | AMin, AMin | AMax, AMax => true
  | _, _ => false
  end.

Lemma agg_kind_eqb_sound a b : agg_kind_eqb a b = true -> a = b.
Proof. destruct a, b; simpl; congruence. Qed.

(** An output column of a grouped head: the [i]-th key, an aggregate with
    the position of its argument column, or an ill-formed column (no
    value: the Rust contract rejects it). *)
Inductive gcol : Type :=
| GKey (i : nat)
| GAgg (k : agg_kind) (arg : option nat)
| GBad.

Definition gcol_eqb (a b : gcol) : bool :=
  match a, b with
  | GKey i, GKey j => Nat.eqb i j
  | GAgg k x, GAgg l y =>
      agg_kind_eqb k l &&
      match x, y with Some i, Some j => Nat.eqb i j | None, None => true | _, _ => false end
  | GBad, GBad => true
  | _, _ => false
  end.

Lemma gcol_eqb_sound a b : gcol_eqb a b = true -> a = b.
Proof.
  destruct a as [i|k x|], b as [j|l y|]; simpl; try discriminate; intros E.
  - apply Nat.eqb_eq in E. subst. reflexivity.
  - apply andb_true_iff in E as [E1 E2]. apply agg_kind_eqb_sound in E1. subst l.
    destruct x as [i|], y as [j|]; try discriminate; [apply Nat.eqb_eq in E2; subst|]; reflexivity.
  - reflexivity.
Qed.

(** An RA′ aggregate binding [name : T = kind(arg);] (the type is dropped). *)
Definition aggregate : Type := (string * agg_kind * option string)%type.
Definition agg_name (a : aggregate) : string := fst (fst a).

Definition aggregate_eqb (a b : aggregate) : bool :=
  String.eqb (fst (fst a)) (fst (fst b)) && agg_kind_eqb (snd (fst a)) (snd (fst b)) &&
  match snd a, snd b with
  | Some x, Some y => String.eqb x y
  | None, None => true
  | _, _ => false
  end.

Lemma aggregate_eqb_sound a b : aggregate_eqb a b = true -> a = b.
Proof.
  destruct a as [[n k] x], b as [[m l] y]. unfold aggregate_eqb. simpl.
  intros E. apply andb_true_iff in E as [E E3]. apply andb_true_iff in E as [E1 E2].
  apply String.eqb_eq in E1. apply agg_kind_eqb_sound in E2. subst.
  destruct x, y; try discriminate; [apply String.eqb_eq in E3; subst|]; reflexivity.
Qed.

Fixpoint pos_of (x : string) (l : list string) : option nat :=
  match l with
  | [] => None
  | y :: l' => if String.eqb x y then Some 0 else option_map S (pos_of x l')
  end.

Lemma map_fst_combine {A B} (l : list A) (l' : list B) :
  List.length l = List.length l' -> map fst (combine l l') = l.
Proof. revert l'. induction l as [|a l IH]; intros [|b l'] E; simpl in *; try discriminate; auto. f_equal. auto. Qed.

Section Group.
Context {V Rust : Type} (H : Host V Rust).
Notation row := (row V).

(** ** Folds *)

Fixpoint extremum (le : V -> V -> bool) (l : list V) : option V :=
  match l with
  | [] => None
  | x :: l' =>
      match extremum le l' with
      | None => Some x
      | Some y => if le x y then Some x else Some y
      end
  end.

(** The value of one fold over the [n] valuations of a group, given the
    argument values ([None]: no argument). *)
Definition fold_group (k : agg_kind) (n : nat) (args : option (list V)) : option V :=
  match k, args with
  | ACount, None => Some (v_count H n)
  | ACount, Some _ => None
  | _, None => None
  | ASum, Some vs => v_sum H vs
  | AMin, Some vs => Some (v_option H (extremum (v_leb H) vs))
  | AMax, Some vs => Some (v_option H (extremum (fun a b => v_leb H b a) vs))
  end.

(** ** Tuple reading: [ganswers] *)

Definition proj (ps : list nat) (u : list V) : option (list V) := mapM (nth_error u) ps.

Definition gcol_value (kv : list V) (ms : list (list V)) (c : gcol) : option V :=
  match c with
  | GKey i => nth_error kv i
  | GAgg k None => fold_group k (List.length ms) None
  | GAgg k (Some i) => vs <- mapM (fun m => nth_error m i) ms ;; fold_group k (List.length ms) (Some vs)
  | GBad => None
  end.

(** A group: the key values [kv] and a duplicate-free enumeration [ms] of
    the tuples of [T] with those key values; nonempty unless the key list is
    empty (the one global group).  The answer is the head evaluated on it. *)
Definition ganswers (T : list V -> Prop) (kp : list nat) (hd : list gcol) (t : list V) : Prop :=
  exists kv ms, List.length kv = List.length kp /\ NoDup ms /\
    (forall m, In m ms <-> T m /\ proj kp m = Some kv) /\
    (ms <> [] \/ kp = []) /\ mapM (gcol_value kv ms) hd = Some t.

Lemma ganswers_ext (T1 T2 : list V -> Prop) kp hd t :
  (forall u, T1 u <-> T2 u) -> ganswers T1 kp hd t <-> ganswers T2 kp hd t.
Proof.
  intros E. unfold ganswers. split; intros [kv [ms [L [N [M R]]]]]; exists kv, ms;
    (split; [exact L|split; [exact N|split; [|exact R]]]); intros w; rewrite M, E; reflexivity.
Qed.

Lemma ganswers_member (T : list V -> Prop) kp hd t :
  ganswers T kp hd t -> kp <> [] -> exists u, T u.
Proof.
  intros [kv [ms [_ [_ [M [Ne _]]]]]] Hk. destruct Ne as [Ne|Ne]; [|contradiction].
  destruct ms as [|m ms]; [congruence|]. exists m. apply M. left. reflexivity.
Qed.

(** ** Row reading: [group_den] *)

Definition row_same (a b : row) : Prop := forall x, lookup a x = lookup b x.

Definition agg_row (h : row) (ms : list row) (a : aggregate) : option V :=
  match snd a with
  | None => fold_group (snd (fst a)) (List.length ms) None
  | Some x => vs <- mapM (fun m => env h m x) ms ;; fold_group (snd (fst a)) (List.length ms) (Some vs)
  end.

Definition group_den (h : row) (S : row -> Prop) (keys : list string) (aggs : list aggregate)
    (r : row) : Prop :=
  exists kv ms, List.length kv = List.length keys /\ ForallOrdPairs (fun a b => ~ row_same a b) ms /\
    (forall m, In m ms -> S m /\ mapM (env h m) keys = Some kv) /\
    (forall x, S x -> mapM (env h x) keys = Some kv -> exists m, In m ms /\ row_same x m) /\
    (ms <> [] \/ keys = []) /\
    exists avs, mapM (agg_row h ms) aggs = Some avs /\
      r = combine keys kv ++ combine (map agg_name aggs) avs.

(** ** List lemmas *)

Lemma mapM_length {A B} (f : A -> option B) l out : mapM f l = Some out -> List.length out = List.length l.
Proof.
  revert out. induction l as [|a l IH]; simpl; intros out E; [inversion E; reflexivity|].
  apply bind_some in E as [b [_ E]]. apply bind_some in E as [bs [Ebs E]]. inversion E; subst.
  simpl. f_equal. auto.
Qed.

Lemma mapM_nth {A B} (f : A -> option B) l out i x :
  mapM f l = Some out -> nth_error l i = Some x -> nth_error out i = f x.
Proof.
  revert out i. induction l as [|a l IH]; simpl; intros out i E Ei; [destruct i; discriminate|].
  apply bind_some in E as [b [Eb E]]. apply bind_some in E as [bs [Ebs E]]. inversion E; subst.
  destruct i as [|i]; simpl in *; [inversion Ei; subst; auto|]. apply IH; auto.
Qed.

Lemma mapM_ext_in {A B} (f g : A -> option B) l :
  (forall x, In x l -> f x = g x) -> mapM f l = mapM g l.
Proof.
  induction l as [|a l IH]; simpl; intros Hfg; auto.
  rewrite (Hfg a (or_introl eq_refl)), IH; auto.
Qed.

Lemma mapM_in_some {A B} (f : A -> option B) l out x :
  mapM f l = Some out -> In x l -> exists y, f x = Some y.
Proof.
  revert out. induction l as [|a l IH]; simpl; intros out E Hx; [destruct Hx|].
  apply bind_some in E as [b [Eb E]]. apply bind_some in E as [bs [Ebs E]].
  destruct Hx as [<-|Hx]; eauto.
Qed.

Lemma mapM_total {A B} (f : A -> option B) l :
  (forall x, In x l -> exists y, f x = Some y) -> exists out, mapM f l = Some out.
Proof.
  induction l as [|a l IH]; simpl; intros Hf; [eauto|].
  destruct (Hf a (or_introl eq_refl)) as [b Eb]. rewrite Eb. simpl.
  destruct IH as [bs Ebs]; [intros x Hx; apply Hf; auto|]. rewrite Ebs. simpl. eauto.
Qed.

Lemma mapM_Forall2 {A B} (f : A -> option B) l out : mapM f l = Some out <-> Forall2 (fun a b => f a = Some b) l out.
Proof.
  revert out. induction l as [|a l IH]; simpl; intros out.
  - split; [intros E; inversion E; constructor|intros F; inversion F; reflexivity].
  - split.
    + intros E. apply bind_some in E as [b [Eb E]]. apply bind_some in E as [bs [Ebs E]].
      inversion E; subst. constructor; auto. apply IH. exact Ebs.
    + intros F. inversion F as [|? b ? bs Eb Fs]; subst. rewrite Eb. simpl.
      rewrite (proj2 (IH bs) Fs). reflexivity.
Qed.

Lemma Forall2_mapM {A B C} (R : A -> B -> Prop) (f : A -> option C) (g : B -> option C) l1 l2 :
  Forall2 R l1 l2 -> (forall a b, R a b -> f a = g b) -> mapM f l1 = mapM g l2.
Proof. induction 1 as [|a b l1 l2 Rab _ IH]; simpl; intros Hfg; auto. rewrite (Hfg a b Rab), IH; auto. Qed.

Lemma Forall2_in_l {A B} (R : A -> B -> Prop) l1 l2 x :
  Forall2 R l1 l2 -> In x l1 -> exists y, In y l2 /\ R x y.
Proof.
  induction 1 as [|a b l1 l2 Rab _ IH]; simpl; intros Hx; [destruct Hx|].
  destruct Hx as [<-|Hx]; [exists b; auto|]. destruct (IH Hx) as [y [Hy Ry]]. exists y; auto.
Qed.

Lemma Forall2_in_r {A B} (R : A -> B -> Prop) l1 l2 y :
  Forall2 R l1 l2 -> In y l2 -> exists x, In x l1 /\ R x y.
Proof.
  induction 1 as [|a b l1 l2 Rab _ IH]; simpl; intros Hy; [destruct Hy|].
  destruct Hy as [<-|Hy]; [exists a; auto|]. destruct (IH Hy) as [x [Hx Rx]]. exists x; auto.
Qed.

Lemma Forall2_choice {A B} (R : A -> B -> Prop) (l2 : list B) :
  (forall y, In y l2 -> exists x, R x y) -> exists l1, Forall2 R l1 l2.
Proof.
  induction l2 as [|b l2 IH]; intros Hl; [exists []; constructor|].
  destruct (Hl b (or_introl eq_refl)) as [a Ra].
  destruct IH as [l1 F]; [intros y Hy; apply Hl; right; exact Hy|]. exists (a :: l1). constructor; auto.
Qed.

Lemma pos_of_nth x l i : pos_of x l = Some i -> nth_error l i = Some x.
Proof.
  revert i. induction l as [|y l IH]; simpl; intros i E; [discriminate|].
  destruct (String.eqb x y) eqn:Exy; [apply String.eqb_eq in Exy; inversion E; subst; reflexivity|].
  destruct (pos_of x l) as [j|] eqn:Ej; simpl in E; [|discriminate]. inversion E; subst. simpl. auto.
Qed.

Lemma pos_of_lt x l i : pos_of x l = Some i -> i < List.length l.
Proof. intros E. apply nth_error_Some. rewrite (pos_of_nth _ _ _ E). discriminate. Qed.

Lemma pos_of_none x l : pos_of x l = None <-> ~ In x l.
Proof.
  induction l as [|y l IH]; simpl; [tauto|].
  destruct (String.eqb x y) eqn:Exy.
  - apply String.eqb_eq in Exy. subst. split; [discriminate|intros C; exfalso; auto].
  - apply String.eqb_neq in Exy. destruct (pos_of x l) as [j|] eqn:Ej; simpl.
    + split; [discriminate|]. intros C. exfalso. apply C. right.
      apply (nth_error_In _ j). apply pos_of_nth. exact Ej.
    + split; [|reflexivity]. intros _ [E|E]; [congruence|]. apply IH in E; auto.
Qed.

Lemma lookup_app (l1 l2 : row) x :
  lookup (l1 ++ l2) x = match lookup l1 x with Some v => Some v | None => lookup l2 x end.
Proof. induction l1 as [|[y v] l1 IH]; simpl; auto. destruct (String.eqb x y); auto. Qed.

Lemma lookup_combine (ks : list string) (vs : list V) x :
  List.length vs = List.length ks ->
  lookup (combine ks vs) x = match pos_of x ks with Some i => nth_error vs i | None => None end.
Proof.
  revert vs. induction ks as [|k ks IH]; intros [|v vs] El; simpl in *; try discriminate; auto.
  destruct (String.eqb x k); auto. rewrite IH by lia. destruct (pos_of x ks); reflexivity.
Qed.

Lemma lookup_combine_aggs (f : aggregate -> option V) (aggs : list aggregate) avs x :
  mapM f aggs = Some avs ->
  lookup (combine (map agg_name aggs) avs) x =
  match find (fun a => String.eqb (agg_name a) x) aggs with Some a => f a | None => None end.
Proof.
  revert avs. induction aggs as [|a aggs IH]; simpl; intros avs E; [inversion E; reflexivity|].
  apply bind_some in E as [b [Eb E]]. apply bind_some in E as [bs [Ebs E]]. inversion E; subst.
  simpl. rewrite (String.eqb_sym x). destruct (String.eqb (agg_name a) x); auto.
Qed.

(** ** Folds do not depend on the order of the valuations *)

Section Extremum.
Variable le : V -> V -> bool.
Hypothesis le_refl : forall a, le a a = true.
Hypothesis le_trans : forall a b c, le a b = true -> le b c = true -> le a c = true.
Hypothesis le_antisym : forall a b, le a b = true -> le b a = true -> a = b.
Hypothesis le_total : forall a b, le a b = true \/ le b a = true.

Lemma extremum_none l : extremum le l = None <-> l = [].
Proof.
  destruct l as [|x l]; simpl; [tauto|]. destruct (extremum le l); [destruct (le x v)|]; split; discriminate.
Qed.

Lemma extremum_spec l m : extremum le l = Some m -> In m l /\ forall y, In y l -> le m y = true.
Proof.
  revert m. induction l as [|x l IH]; simpl; intros m E; [discriminate|].
  destruct (extremum le l) as [y0|] eqn:Ey.
  - destruct (IH y0 eq_refl) as [Hy0 Hle].
    destruct (le x y0) eqn:Exy; injection E as <-.
    + split; [left; reflexivity|]. intros y [<-|Hy]; auto. eapply le_trans; [exact Exy|]. auto.
    + split; [right; exact Hy0|]. intros y [<-|Hy]; [|auto].
      destruct (le_total y0 x) as [A|A]; [exact A|]. congruence.
  - apply extremum_none in Ey. subst. inversion E; subst. split; auto. intros y [<-|[]]; auto.
Qed.

Lemma extremum_perm l1 l2 : Permutation l1 l2 -> extremum le l1 = extremum le l2.
Proof.
  intros P. destruct (extremum le l1) as [m1|] eqn:E1, (extremum le l2) as [m2|] eqn:E2.
  - destruct (extremum_spec l1 m1 E1) as [I1 L1]. destruct (extremum_spec l2 m2 E2) as [I2 L2].
    f_equal. apply le_antisym.
    + apply L1. apply (Permutation_in _ (Permutation_sym P)). exact I2.
    + apply L2. apply (Permutation_in _ P). exact I1.
  - apply extremum_none in E2. subst. apply Permutation_sym, Permutation_nil in P. subst. discriminate.
  - apply extremum_none in E1. subst. apply Permutation_nil in P. subst. discriminate.
  - reflexivity.
Qed.
End Extremum.

Lemma fold_group_perm k n vs1 vs2 :
  Permutation vs1 vs2 -> fold_group k n (Some vs1) = fold_group k n (Some vs2).
Proof.
  intros P. destruct k; simpl; auto.
  - apply (v_sum_perm H). exact P.
  - rewrite (extremum_perm (v_leb H) (v_leb_refl H) (v_leb_trans H) (v_leb_antisym H) (v_leb_total H) _ _ P).
    reflexivity.
  - rewrite (extremum_perm (fun a b => v_leb H b a) (v_leb_refl H)
              (fun a b c A B => v_leb_trans H c b a B A) (fun a b A B => v_leb_antisym H a b B A)
              (fun a b => v_leb_total H b a) _ _ P).
    reflexivity.
Qed.

(** ** From rows to tuples *)

(** The column of a grouped RA′ output name: an aggregate binding (its
    argument by position in [cols]) or a key (by position in [keys]). *)
Definition agg_col (cols : list string) (a : aggregate) : option gcol :=
  match snd a with
  | None => Some (GAgg (snd (fst a)) None)
  | Some x => option_map (fun i => GAgg (snd (fst a)) (Some i)) (pos_of x cols)
  end.

Definition out_col (keys : list string) (aggs : list aggregate) (cols : list string) (n : string)
  : option gcol :=
  match find (fun a => String.eqb (agg_name a) n) aggs with
  | Some a => agg_col cols a
  | None => option_map GKey (pos_of n keys)
  end.

Lemma lookup_dom_some (r : row) k : In k (dom r) -> exists v, lookup r k = Some v.
Proof.
  induction r as [|[y w] r IH]; simpl; [intros []|]. intros Hk.
  destruct (String.eqb k y) eqn:E; [eauto|]. apply IH. destruct Hk as [->|Hk]; auto.
  rewrite String.eqb_refl in E. discriminate.
Qed.

Lemma lookup_dom_none (r : row) k : ~ In k (dom r) -> lookup r k = None.
Proof.
  induction r as [|[y w] r IH]; simpl; auto. intros Hk.
  destruct (String.eqb k y) eqn:E; [apply String.eqb_eq in E; subst; exfalso; auto|]. auto.
Qed.

Lemma find_agg_name (aggs : list aggregate) a :
  NoDup (map agg_name aggs) -> In a aggs ->
  find (fun b => String.eqb (agg_name b) (agg_name a)) aggs = Some a.
Proof.
  induction aggs as [|b aggs IH]; simpl; intros Nd Ha; [destruct Ha|]. inversion Nd as [|? ? Nb Nd']; subst.
  destruct Ha as [<-|Ha]; [rewrite String.eqb_refl; reflexivity|].
  destruct (String.eqb (agg_name b) (agg_name a)) eqn:E; [|auto].
  apply String.eqb_eq in E. exfalso. apply Nb. rewrite E. apply in_map. exact Ha.
Qed.

Section Bridge.
Variables (h : row) (S : row -> Prop) (keys : list string) (aggs : list aggregate)
          (cols hs : list string) (kp : list nat) (ohead : list string) (hd : list gcol).
Hypothesis Hh : forall x, S x -> forall k, In k (dom x) <-> In k hs.
Hypothesis Hc : forall k, In k hs -> In k cols.
Hypothesis Ht : forall x, S x -> exists u, output h cols x = Some u.
Hypothesis Hkp : mapM (fun k => pos_of k cols) keys = Some kp.
Hypothesis Hnd : NoDup (map agg_name aggs).
Hypothesis Hdj : forall a, In a aggs -> ~ In (agg_name a) keys.
Hypothesis Hcov : forall a, In a aggs -> In (agg_name a) ohead.
Hypothesis Hhd : mapM (out_col keys aggs cols) ohead = Some hd.

Let T (u : list V) : Prop := exists x, S x /\ output h cols x = Some u.
Let R (m : row) (u : list V) : Prop := S m /\ output h cols m = Some u.

Lemma output_env (x : row) l : output h l x = mapM (env h x) l.
Proof. reflexivity. Qed.

Lemma keys_proj_gen x u ks kp0 :
  output h cols x = Some u -> mapM (fun k => pos_of k cols) ks = Some kp0 -> mapM (env h x) ks = proj kp0 u.
Proof.
  rewrite output_env. intros Eu. revert kp0.
  induction ks as [|k ks IH]; simpl; intros kp0 E; [inversion E; reflexivity|].
  apply bind_some in E as [i [Ei E]]. apply bind_some in E as [is [Eis E]]. inversion E; subst.
  unfold proj in *. cbn [mapM]. rewrite (IH is Eis), (mapM_nth _ _ _ _ _ Eu (pos_of_nth _ _ _ Ei)).
  reflexivity.
Qed.

Lemma keys_proj x u : output h cols x = Some u -> mapM (env h x) keys = proj kp u.
Proof. intros Eu. exact (keys_proj_gen x u keys kp Eu Hkp). Qed.

Lemma arg_nth x u a i : output h cols x = Some u -> pos_of a cols = Some i -> env h x a = nth_error u i.
Proof. rewrite output_env. intros Eu Ei. symmetry. exact (mapM_nth _ _ _ _ _ Eu (pos_of_nth _ _ _ Ei)). Qed.

Lemma out_inj x y u : S x -> S y -> output h cols x = Some u -> output h cols y = Some u -> row_same x y.
Proof.
  intros Sx Sy Ex Ey n. destruct (in_dec string_dec n hs) as [Hn|Hn].
  - destruct (pos_of n cols) as [i|] eqn:Ei; [|apply pos_of_none in Ei; exfalso; auto].
    pose proof (arg_nth x u n i Ex Ei) as Ax. pose proof (arg_nth y u n i Ey Ei) as Ay.
    destruct (lookup_dom_some x n (proj2 (Hh x Sx n) Hn)) as [vx Vx].
    destruct (lookup_dom_some y n (proj2 (Hh y Sy n) Hn)) as [vy Vy].
    unfold env in Ax, Ay. rewrite Vx in Ax. rewrite Vy in Ay. congruence.
  - rewrite (lookup_dom_none x n), (lookup_dom_none y n); auto.
    + intros D. apply Hn. apply (Hh y Sy n). exact D.
    + intros D. apply Hn. apply (Hh x Sx n). exact D.
Qed.

Lemma same_output x y : row_same x y -> output h cols x = output h cols y.
Proof. intros E. rewrite !output_env. apply mapM_ext_in. intros n _. unfold env. rewrite E. reflexivity. Qed.

Lemma same_env x y n : row_same x y -> env h x n = env h y n.
Proof. intros E. unfold env. rewrite E. reflexivity. Qed.

Lemma agg_row_col kv ms us a c :
  Forall2 R ms us -> agg_col cols a = Some c -> agg_row h ms a = gcol_value kv us c.
Proof.
  intros F Ec. pose proof (Forall2_length F) as L. destruct a as [[n k] [x|]]; unfold agg_row, agg_col in *; simpl in *.
  - destruct (pos_of x cols) as [i|] eqn:Ei; simpl in Ec; [|discriminate]. inversion Ec; subst. simpl.
    rewrite L. rewrite (Forall2_mapM R (fun m => env h m x) (fun u => nth_error u i) ms us F); auto.
    intros m u [_ Em]. apply (arg_nth m u x i Em Ei).
  - inversion Ec; subst. simpl. rewrite L. reflexivity.
Qed.

Lemma head_value kv ms us avs t0 :
  List.length kv = List.length keys -> Forall2 R ms us -> mapM (agg_row h ms) aggs = Some avs ->
  output h ohead (combine keys kv ++ combine (map agg_name aggs) avs) = Some t0 <->
  mapM (gcol_value kv us) hd = Some t0.
Proof.
  intros Lk F Ea. rewrite output_env.
  assert (C : forall n c, out_col keys aggs cols n = Some c ->
            env h (combine keys kv ++ combine (map agg_name aggs) avs) n = gcol_value kv us c).
  { intros n c Ec. unfold env. rewrite lookup_app, lookup_combine by exact Lk.
    unfold out_col in Ec. destruct (find (fun a => String.eqb (agg_name a) n) aggs) as [a|] eqn:Ef.
    - apply find_some in Ef as [Ha En]. apply String.eqb_eq in En.
      assert (Pn : pos_of n keys = None) by (apply pos_of_none; rewrite <- En; apply Hdj; exact Ha).
      rewrite Pn, (lookup_combine_aggs (agg_row h ms) aggs avs n Ea).
      rewrite <- En, (find_agg_name aggs a Hnd Ha).
      destruct (mapM_in_some _ _ _ a Ea Ha) as [v Ev]. rewrite Ev. rewrite <- Ev.
      apply (agg_row_col kv ms us a c F Ec).
    - destruct (pos_of n keys) as [i|] eqn:Ei; simpl in Ec; [|discriminate]. inversion Ec; subst. simpl.
      destruct (nth_error kv i) as [v|] eqn:Ev; [reflexivity|].
      apply nth_error_None in Ev. pose proof (pos_of_lt _ _ _ Ei). lia. }
  apply mapM_Forall2 in Hhd.
  rewrite (Forall2_mapM (fun n c => out_col keys aggs cols n = Some c) _ (gcol_value kv us) ohead hd Hhd C).
  reflexivity.
Qed.

Lemma nodup_image ms us :
  ForallOrdPairs (fun a b => ~ row_same a b) ms -> Forall2 R ms us -> NoDup us.
Proof.
  intros P F. induction F as [|m u ms us Rmu F IH]; [constructor|].
  inversion P as [|? ? Pm P']; subst. constructor; [|auto].
  intros Hu. destruct (Forall2_in_r R ms us u F Hu) as [m' [Hm' Rm']].
  rewrite Forall_forall in Pm. apply (Pm m' Hm').
  destruct Rmu as [Sm Em], Rm' as [Sm' Em']. exact (out_inj m m' u Sm Sm' Em Em').
Qed.

Lemma fop_preimage ms us :
  NoDup us -> Forall2 R ms us -> ForallOrdPairs (fun a b => ~ row_same a b) ms.
Proof.
  intros N F. induction F as [|m u ms us Rmu F IH]; [constructor|].
  inversion N as [|? ? Nu N']; subst. constructor; [|auto].
  apply Forall_forall. intros m' Hm' Same. destruct (Forall2_in_l R ms us m' F Hm') as [u' [Hu' [_ Eu']]].
  destruct Rmu as [_ Eu]. rewrite (same_output m m' Same) in Eu. rewrite Eu in Eu'. inversion Eu'; subst. auto.
Qed.

Theorem group_bridge t :
  (exists r, group_den h S keys aggs r /\ output h ohead r = Some t) <-> ganswers T kp hd t.
Proof.
  pose proof (mapM_length _ _ _ Hkp) as Lkp. split.
  - intros [r [[kv [ms [Lk [Pms [Mem [Cov [Ne [avs [Ea ->]]]]]]]]] Ho]].
    destruct (mapM_total (output h cols) ms) as [us Eus].
    { intros m Hm. destruct (Ht m (proj1 (Mem m Hm))) as [u Eu]. eauto. }
    assert (F : Forall2 R ms us).
    { apply mapM_Forall2 in Eus. clear -Eus Mem. induction Eus as [|m u ms us Eu _ IH]; constructor.
      - split; auto. apply (Mem m). left. reflexivity.
      - apply IH. intros m' Hm'. apply Mem. right. exact Hm'. }
    exists kv, us. split; [lia|]. split; [exact (nodup_image ms us Pms F)|]. split; [|split].
    + intros u. split.
      * intros Hu. destruct (Forall2_in_r R ms us u F Hu) as [m [Hm [Sm Em]]]. split; [exists m; auto|].
        rewrite <- (keys_proj m u Em). apply (Mem m Hm).
      * intros [[x [Sx Ex]] Pu]. rewrite <- (keys_proj x u Ex) in Pu.
        destruct (Cov x Sx Pu) as [m [Hm Same]].
        destruct (Forall2_in_l R ms us m F Hm) as [u' [Hu' [_ Eu']]].
        rewrite <- (same_output x m Same), Ex in Eu'. inversion Eu'; subst. exact Hu'.
    + destruct Ne as [Ne|Ne]; [left|right].
      * intros ->. inversion F; subst. auto.
      * subst. inversion Hkp. reflexivity.
    + rewrite <- (head_value kv ms us avs t Lk F Ea). exact Ho.
  - intros [kv [us [Lk [Nus [Mem [Ne Hv]]]]]].
    destruct (Forall2_choice R us) as [ms F].
    { intros u Hu. destruct (proj1 (Mem u) Hu) as [[x [Sx Ex]] _]. exists x. split; auto. }
    assert (Lk' : List.length kv = List.length keys) by lia.
    assert (Ea : exists avs, mapM (agg_row h ms) aggs = Some avs).
    { apply mapM_total. intros a Ha.
      pose proof (proj1 (mapM_Forall2 _ _ _) Hhd) as Fh.
      destruct (Forall2_in_l _ _ _ _ Fh (Hcov a Ha)) as [c [Hc' Ec]].
      unfold out_col in Ec. rewrite (find_agg_name aggs a Hnd Ha) in Ec.
      rewrite (agg_row_col kv ms us a c F Ec).
      destruct (mapM_in_some _ _ _ c Hv Hc') as [v Ev]. eauto. }
    destruct Ea as [avs Ea].
    exists (combine keys kv ++ combine (map agg_name aggs) avs). split.
    + exists kv, ms. split; [exact Lk'|]. split; [exact (fop_preimage ms us Nus F)|]. split; [|split; [|split]].
      * intros m Hm. destruct (Forall2_in_l R ms us m F Hm) as [u [Hu [Sm Em]]]. split; auto.
        rewrite (keys_proj m u Em). exact (proj2 (proj1 (Mem u) Hu)).
      * intros x Sx Kx. destruct (Ht x Sx) as [u Eu].
        assert (Hu : In u us) by (apply Mem; split; [exists x; auto|rewrite <- (keys_proj x u Eu); exact Kx]).
        destruct (Forall2_in_r R ms us u F Hu) as [m [Hm [Sm Em]]].
        exists m. split; auto. exact (out_inj x m u Sx Sm Eu Em).
      * destruct Ne as [Ne|Ne]; [left|right].
        -- intros ->. inversion F; subst. auto.
        -- subst. destruct keys; [reflexivity|]. simpl in Hkp. destruct (pos_of s cols); simpl in Hkp; [|discriminate].
           destruct (mapM (fun k => pos_of k cols) l); simpl in Hkp; discriminate.
      * exists avs. split; auto.
    + apply (head_value kv ms us avs t Lk' F Ea). exact Hv.
Qed.

End Bridge.

(** ** The executable reading of [ganswers] *)

Definition key_test (kp : list nat) (kv : list V) (u : list V) : bool :=
  match proj kp u with Some k => tuple_eqb H kv k | None => false end.

Definition ginterp (ts : list (list V)) (kp : list nat) (hd : list gcol) : option (list (list V)) :=
  let us := dedup (tuple_eqb H) ts in
  ks <- mapM (proj kp) us ;;
  let kvs := match kp with [] => [[]] | _ :: _ => dedup (tuple_eqb H) ks end in
  mapM (fun kv => mapM (gcol_value kv (filter (key_test kp kv) us)) hd) kvs.

Lemma tuple_eqb_iff a b : tuple_eqb H a b = true <-> a = b.
Proof.
  split; [apply tuple_eqb_sound|]. intros ->. unfold tuple_eqb. induction b as [|x b IH]; simpl; auto.
  rewrite (v_eqb_refl H), IH. reflexivity.
Qed.

Lemma dedup_NoDup {A} (eqb : A -> A -> bool) :
  (forall a b, eqb a b = true <-> a = b) -> forall l, NoDup (dedup eqb l).
Proof.
  intros Heq l. induction l as [|x l IH]; simpl; [constructor|].
  destruct (existsb (eqb x) l) eqn:E; auto. constructor; auto.
  intros Hx. rewrite (dedup_In eqb (fun a b => proj1 (Heq a b))) in Hx.
  assert (existsb (eqb x) l = true) by (apply existsb_exists; exists x; split; auto; apply Heq; reflexivity).
  congruence.
Qed.

Lemma mapM_perm {A B} (f : A -> option B) l1 l2 a1 :
  Permutation l1 l2 -> mapM f l1 = Some a1 -> exists a2, mapM f l2 = Some a2 /\ Permutation a1 a2.
Proof.
  intros P. revert a1. induction P as [|x l1 l2 _ IH|x y l|l1 l2 l3 _ IH1 _ IH2]; intros a1 E.
  - exists a1. auto.
  - cbn [mapM] in *. apply bind_some in E as [b [Eb E]]. apply bind_some in E as [bs [Ebs E]].
    inversion E; subst. destruct (IH bs Ebs) as [cs [Ecs Pc]]. exists (b :: cs).
    rewrite Eb. simpl. rewrite Ecs. split; auto.
  - cbn [mapM] in *. apply bind_some in E as [b [Eb E]]. apply bind_some in E as [bs [Ebs E]].
    inversion E; subst. apply bind_some in Ebs as [c [Ec Ebs]]. apply bind_some in Ebs as [cs [Ecs Ebs]].
    inversion Ebs; subst. exists (c :: b :: cs). rewrite Ec. simpl. rewrite Eb. simpl. rewrite Ecs.
    split; [reflexivity|]. apply perm_swap.
  - destruct (IH1 a1 E) as [a2 [E2 P2]]. destruct (IH2 a2 E2) as [a3 [E3 P3]].
    exists a3. split; auto. eapply Permutation_trans; eauto.
Qed.

Lemma gcol_value_perm kv ms1 ms2 c :
  Permutation ms1 ms2 -> gcol_value kv ms1 c = gcol_value kv ms2 c.
Proof.
  intros P. pose proof (Permutation_length P) as L.
  destruct c as [i|k [i|]|]; simpl; auto; [|rewrite L; reflexivity].
  destruct (mapM (fun m => nth_error m i) ms1) as [a1|] eqn:E1.
  - destruct (mapM_perm _ _ _ _ P E1) as [a2 [E2 P2]]. rewrite E2. simpl. rewrite L.
    apply fold_group_perm. exact P2.
  - destruct (mapM (fun m => nth_error m i) ms2) as [a2|] eqn:E2; [|reflexivity].
    destruct (mapM_perm _ _ _ _ (Permutation_sym P) E2) as [a1 [E1' _]]. congruence.
Qed.

Theorem ginterp_sound (T : list V -> Prop) ts kp hd out :
  (forall u, In u ts <-> T u) -> ginterp ts kp hd = Some out ->
  forall t, In t out <-> ganswers T kp hd t.
Proof.
  intros HT. unfold ginterp. intros E. apply bind_some in E as [ks [Eks E]].
  set (us := dedup (tuple_eqb H) ts) in *.
  assert (Hus : forall u, In u us <-> T u).
  { intros u. unfold us. rewrite (dedup_In _ (tuple_eqb_sound H)). apply HT. }
  assert (Nus : NoDup us) by (apply dedup_NoDup; exact tuple_eqb_iff).
  assert (Kt : forall kv u, key_test kp kv u = true <-> proj kp u = Some kv).
  { intros kv u. unfold key_test. destruct (proj kp u) as [k|]; [rewrite tuple_eqb_iff|]; split; congruence. }
  assert (Mf : forall kv m, In m (filter (key_test kp kv) us) <-> T m /\ proj kp m = Some kv).
  { intros kv m. rewrite filter_In, Kt, Hus. reflexivity. }
  assert (Kin : forall kv, kp <> [] -> In kv (dedup (tuple_eqb H) ks) <-> exists u, T u /\ proj kp u = Some kv).
  { intros kv _. rewrite (dedup_In _ (tuple_eqb_sound H)), (mapM_spec _ _ _ Eks). setoid_rewrite Hus. reflexivity. }
  intros t. rewrite (mapM_spec _ _ _ E). split.
  - intros [kv [Hkv Ev]]. exists kv, (filter (key_test kp kv) us).
    split; [|split; [apply NoDup_filter; exact Nus|split; [exact (Mf kv)|split; [|exact Ev]]]].
    + destruct kp as [|i kp']; [destruct Hkv as [<-|[]]; reflexivity|].
      destruct (proj1 (Kin kv ltac:(discriminate)) Hkv) as [u [_ Pu]]. unfold proj in Pu.
      apply (mapM_length _ _ _ Pu).
    + destruct kp as [|i kp']; [right; reflexivity|left].
      destruct (proj1 (Kin kv ltac:(discriminate)) Hkv) as [u [Tu Pu]].
      intros Ef. assert (Hu : In u (filter (key_test (i :: kp') kv) us)) by (apply Mf; auto).
      rewrite Ef in Hu. destruct Hu.
  - intros [kv [ms [Lk [Nms [Mem [Ne Ev]]]]]]. exists kv. split.
    + destruct kp as [|i kp']; [destruct kv; [left; reflexivity|discriminate]|].
      apply (Kin kv ltac:(discriminate)). destruct Ne as [Ne|Ne]; [|discriminate].
      destruct ms as [|m ms']; [congruence|]. exists m. apply Mem. left. reflexivity.
    + rewrite <- Ev. apply mapM_ext_in. intros c _. apply gcol_value_perm.
      apply NoDup_Permutation; [apply NoDup_filter; exact Nus|exact Nms|].
      intros m. rewrite Mf, Mem. reflexivity.
Qed.

(** ** The executable reading of [group_den] *)

Definition vopt_eqb (a b : option V) : bool :=
  match a, b with Some x, Some y => v_eqb H x y | None, None => true | _, _ => false end.

Definition same_rowb (a b : row) : bool :=
  forallb (fun x => vopt_eqb (lookup a x) (lookup b x)) (dom a ++ dom b).

Lemma same_rowb_spec a b : same_rowb a b = true <-> row_same a b.
Proof.
  unfold same_rowb, row_same. rewrite forallb_forall. split.
  - intros F x. destruct (in_dec string_dec x (dom a ++ dom b)) as [Hx|Hx].
    + specialize (F x Hx). destruct (lookup a x), (lookup b x); simpl in F; try discriminate; auto.
      apply (v_eqb_spec H) in F. subst. reflexivity.
    + rewrite !lookup_dom_none; auto; intros D; apply Hx; apply in_or_app; auto.
  - intros E x _. rewrite E. destruct (lookup b x); simpl; auto. apply (v_eqb_spec H). reflexivity.
Qed.

Fixpoint dedup_same (l : list row) : list row :=
  match l with
  | [] => []
  | x :: l' => if existsb (same_rowb x) l' then dedup_same l' else x :: dedup_same l'
  end.

Lemma dedup_same_in l x : In x (dedup_same l) -> In x l.
Proof.
  induction l as [|y l IH]; simpl; auto. destruct (existsb (same_rowb y) l); simpl; [auto|].
  intros [->|Hx]; auto.
Qed.

Lemma dedup_same_cover l x : In x l -> exists y, In y (dedup_same l) /\ row_same x y.
Proof.
  revert x. induction l as [|z l IH]; simpl; intros x; [intros []|]. intros Hx.
  destruct (existsb (same_rowb z) l) eqn:E.
  - destruct Hx as [<-|Hx]; [|apply IH; exact Hx].
    apply existsb_exists in E as [w [Hw Ew]]. apply same_rowb_spec in Ew.
    destruct (IH w Hw) as [y [Hy Ey]]. exists y. split; auto. intros n. rewrite Ew. apply Ey.
  - destruct Hx as [<-|Hx]; [exists z; split; [left; reflexivity|intros n; reflexivity]|].
    destruct (IH x Hx) as [y [Hy Ey]]. exists y. split; [right|]; auto.
Qed.

Lemma dedup_same_fop l : ForallOrdPairs (fun a b => ~ row_same a b) (dedup_same l).
Proof.
  induction l as [|x l IH]; simpl; [constructor|]. destruct (existsb (same_rowb x) l) eqn:E; auto.
  constructor; auto. apply Forall_forall. intros y Hy Sy. apply dedup_same_in in Hy.
  assert (existsb (same_rowb x) l = true) by (apply existsb_exists; exists y; split; auto; apply same_rowb_spec; exact Sy).
  congruence.
Qed.

Lemma fop_filter {A} (P : A -> A -> Prop) (f : A -> bool) l :
  ForallOrdPairs P l -> ForallOrdPairs P (filter f l).
Proof.
  induction 1 as [|a l Fa _ IH]; simpl; [constructor|]. destruct (f a); auto.
  constructor; auto. rewrite Forall_forall in *. intros y Hy. apply filter_In in Hy as [Hy _]. auto.
Qed.

Lemma fop_sym_split {A} (P : A -> A -> Prop) (Psym : forall a b, P a b -> P b a) l1 x l2 :
  ForallOrdPairs P (l1 ++ x :: l2) -> (forall y, In y (l1 ++ l2) -> P x y) /\ ForallOrdPairs P (l1 ++ l2).
Proof.
  induction l1 as [|a l1 IH]; simpl; intros F.
  - inversion F as [|? ? Fx F']; subst. rewrite Forall_forall in Fx. split; [exact Fx|exact F'].
  - inversion F as [|? ? Fa F']; subst. destruct (IH F') as [Hx F2]. rewrite Forall_forall in Fa. split.
    + intros y [<-|Hy]; [apply Psym; apply Fa; apply in_or_app; right; left; reflexivity|apply Hx; exact Hy].
    + constructor; [|exact F2]. apply Forall_forall. intros y Hy. apply Fa.
      apply in_app_or in Hy as [Hy|Hy]; apply in_or_app; [left|right; right]; auto.
Qed.

Lemma nodup_equiv_perm {A B} (R : A -> A -> Prop) (f : A -> B)
    (Rsym : forall a b, R a b -> R b a) (Rtrans : forall a b c, R a b -> R b c -> R a c)
    (Hf : forall a b, R a b -> f a = f b) :
  forall l1 l2, ForallOrdPairs (fun a b => ~ R a b) l1 -> ForallOrdPairs (fun a b => ~ R a b) l2 ->
  (forall a, In a l1 -> exists b, In b l2 /\ R a b) -> (forall b, In b l2 -> exists a, In a l1 /\ R a b) ->
  Permutation (map f l1) (map f l2).
Proof.
  induction l1 as [|x l1 IH]; intros l2 F1 F2 C1 C2.
  - destruct l2 as [|y l2]; [constructor|]. destruct (C2 y (or_introl eq_refl)) as [a [[] _]].
  - destruct (C1 x (or_introl eq_refl)) as [y [Hy Rxy]].
    apply in_split in Hy as [A1 [B1 ->]].
    inversion F1 as [|? ? Fx F1']; subst. rewrite Forall_forall in Fx.
    destruct (fop_sym_split _ (fun a b N E => N (Rsym _ _ E)) A1 y B1 F2) as [Hy F2'].
    rewrite map_app. simpl. rewrite (Hf _ _ Rxy). apply Permutation_cons_app. rewrite <- map_app.
    apply IH; auto.
    + intros a Ha. destruct (C1 a (or_intror Ha)) as [b [Hb Rab]]. apply in_app_or in Hb as [Hb|[<-|Hb]].
      * exists b. split; [apply in_or_app; auto|exact Rab].
      * exfalso. apply (Fx a Ha). exact (Rtrans _ _ _ Rxy (Rsym _ _ Rab)).
      * exists b. split; [apply in_or_app; auto|exact Rab].
    + intros b Hb. assert (Hb' : In b (A1 ++ y :: B1)) by (apply in_app_or in Hb as [Hb|Hb]; apply in_or_app; [left|right; right]; auto).
      destruct (C2 b Hb') as [a [[<-|Ha] Rab]].
      * exfalso. apply (Hy b Hb). exact (Rtrans _ _ _ (Rsym _ _ Rxy) Rab).
      * exists a. auto.
Qed.

Lemma mapM_map_id {A B} (g : A -> option B) l : mapM g l = mapM (fun o => o) (map g l).
Proof. induction l as [|a l IH]; simpl; auto. rewrite IH. reflexivity. Qed.

Lemma agg_row_equiv h ms1 ms2 a :
  ForallOrdPairs (fun a b => ~ row_same a b) ms1 -> ForallOrdPairs (fun a b => ~ row_same a b) ms2 ->
  (forall m, In m ms1 -> exists m', In m' ms2 /\ row_same m m') ->
  (forall m', In m' ms2 -> exists m, In m ms1 /\ row_same m m') ->
  agg_row h ms1 a = agg_row h ms2 a.
Proof.
  intros F1 F2 C1 C2.
  assert (Pm : forall B (g : row -> B), (forall m1 m2, row_same m1 m2 -> g m1 = g m2) ->
                 Permutation (map g ms1) (map g ms2)).
  { intros B g Hg. apply (nodup_equiv_perm row_same g); auto.
    - intros x y E n. symmetry. apply E.
    - intros x y z E1 E2 n. rewrite E1. apply E2. }
  assert (L : List.length ms1 = List.length ms2).
  { rewrite <- (length_map (fun _ => tt) ms1), <- (length_map (fun _ => tt) ms2).
    apply Permutation_length. apply Pm. reflexivity. }
  destruct a as [[n k] [x|]]; unfold agg_row; simpl; [|rewrite L; reflexivity].
  rewrite !(mapM_map_id (fun m => env h m x)).
  assert (P : Permutation (map (fun m => env h m x) ms1) (map (fun m => env h m x) ms2)).
  { apply Pm. intros m1 m2 E. unfold env. rewrite E. reflexivity. }
  destruct (mapM (fun o => o) (map (fun m => env h m x) ms1)) as [a1|] eqn:E1.
  - destruct (mapM_perm _ _ _ _ P E1) as [a2 [E2 P2]]. rewrite E2. simpl. rewrite L. apply fold_group_perm. exact P2.
  - destruct (mapM (fun o => o) (map (fun m => env h m x) ms2)) as [a2|] eqn:E2; [|reflexivity].
    destruct (mapM_perm _ _ _ _ (Permutation_sym P) E2) as [a1 [E1' _]]. congruence.
Qed.

Definition key_of (h : row) (keys : list string) (x : row) : option (list V) := mapM (env h x) keys.

Definition group_interp (h : row) (a : list row) (keys : list string) (aggs : list aggregate)
  : option (list row) :=
  let a' := dedup_same a in
  ks <- mapM (key_of h keys) a' ;;
  let kvs := match keys with [] => [[]] | _ :: _ => dedup (tuple_eqb H) ks end in
  mapM (fun kv =>
          let ms := filter (fun x => match key_of h keys x with Some k => tuple_eqb H kv k | None => false end) a' in
          avs <- mapM (agg_row h ms) aggs ;; Some (combine keys kv ++ combine (map agg_name aggs) avs)) kvs.

Lemma key_of_same h keys x y : row_same x y -> key_of h keys x = key_of h keys y.
Proof. intros E. unfold key_of. apply mapM_ext_in. intros n _. unfold env. rewrite E. reflexivity. Qed.

Theorem group_interp_sound h (S : row -> Prop) a keys aggs out :
  (forall r, In r a <-> S r) -> group_interp h a keys aggs = Some out ->
  forall r, In r out <-> group_den h S keys aggs r.
Proof.
  intros HS E. unfold group_interp in E. apply bind_some in E as [ks [Eks E]].
  set (a' := dedup_same a) in *.
  set (test := fun kv x => match key_of h keys x with Some k => tuple_eqb H kv k | None => false end).
  assert (Tt : forall kv x, test kv x = true <-> key_of h keys x = Some kv).
  { intros kv x. unfold test. destruct (key_of h keys x) as [k|]; [rewrite tuple_eqb_iff|]; split; congruence. }
  assert (Mem : forall kv x, In x (filter (test kv) a') -> S x /\ key_of h keys x = Some kv).
  { intros kv x Hx. apply filter_In in Hx as [Hx T]. split; [apply HS; apply dedup_same_in; exact Hx|apply Tt; exact T]. }
  assert (Cov : forall kv x, S x -> key_of h keys x = Some kv -> exists m, In m (filter (test kv) a') /\ row_same x m).
  { intros kv x Sx Kx. destruct (dedup_same_cover a x (proj2 (HS x) Sx)) as [y [Hy Ey]].
    exists y. split; auto. apply filter_In. split; auto. apply Tt. rewrite <- (key_of_same h keys x y Ey). exact Kx. }
  assert (Kin : forall kv, keys <> [] -> In kv (dedup (tuple_eqb H) ks) <-> exists x, In x a' /\ key_of h keys x = Some kv).
  { intros kv _. rewrite (dedup_In _ (tuple_eqb_sound H)), (mapM_spec _ _ _ Eks). reflexivity. }
  intros r. rewrite (mapM_spec _ _ _ E). split.
  - intros [kv [Hkv Er]]. apply bind_some in Er as [avs [Ea Er]]. injection Er as <-.
    exists kv, (filter (test kv) a'). split; [|split; [apply fop_filter, dedup_same_fop|split; [|split; [|split]]]].
    + destruct keys as [|k ks']; [destruct Hkv as [<-|[]]; reflexivity|].
      destruct (proj1 (Kin kv ltac:(discriminate)) Hkv) as [x [_ Kx]]. unfold key_of in Kx. apply (mapM_length _ _ _ Kx).
    + exact (Mem kv).
    + exact (Cov kv).
    + destruct keys as [|k ks']; [right; reflexivity|left].
      destruct (proj1 (Kin kv ltac:(discriminate)) Hkv) as [x [Hx Kx]].
      intros Ef. assert (Hf : In x (filter (test kv) a')) by (apply filter_In; split; auto; apply Tt; exact Kx).
      rewrite Ef in Hf. destruct Hf.
    + exists avs. auto.
  - intros [kv [ms [Lk [Fms [Mm [Cm [Ne [avs [Ea ->]]]]]]]]]. exists kv. split.
    + destruct keys as [|k ks']; [destruct kv; [left; reflexivity|discriminate]|].
      apply (Kin kv ltac:(discriminate)). destruct Ne as [Ne|Ne]; [|discriminate].
      destruct ms as [|m ms']; [congruence|]. destruct (Mm m (or_introl eq_refl)) as [Sm Km].
      destruct (dedup_same_cover a m (proj2 (HS m) Sm)) as [y [Hy Ey]].
      exists y. split; auto. rewrite <- (key_of_same h _ m y Ey). exact Km.
    + assert (Eq : mapM (agg_row h (filter (test kv) a')) aggs = Some avs).
      { rewrite <- Ea. apply mapM_ext_in. intros ag _. apply agg_row_equiv.
        - apply fop_filter, dedup_same_fop.
        - exact Fms.
        - intros m Hm. destruct (Mem kv m Hm) as [Sm Km]. destruct (Cm m Sm Km) as [m' [Hm' E']]. eauto.
        - intros m' Hm'. destruct (Mm m' Hm') as [Sm Km]. destruct (Cov kv m' Sm Km) as [m [Hm E']].
          exists m. split; auto. intros n. symmetry. apply E'. }
      cbv beta zeta. change (filter _ a') with (filter (test kv) a'). rewrite Eq. reflexivity.
Qed.

End Group.
