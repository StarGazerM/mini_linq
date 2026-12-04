(** * A fast RA′ interpreter that computes exactly [RA.answers]

    [fast_answers] is [RA.answers] with every whole-relation scan replaced by
    a scan of one hash bucket ([Index.v]) and every pairwise deduplication by
    [fdedup].  [fast_answers_eq] proves that it returns the very same value
    as [RA.answers] (the same lists, in the same order), for every host and
    every hash function [vbits]: correctness never depends on the hash.  So
    [RA.answers_sound] carries over unchanged.

    The bucket key of a join or semijoin is the list of columns that every
    row of both operands has ([common]); compatible rows agree on them.  The
    key of an anti-join is its columns; the key of a group is its key
    values. *)

From Stdlib Require Import List String Bool PArith.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational Group.
From MiniLinq Require RA.
From MiniLinqGpuCert Require Import Index.

Section Fast.
Context {V Rust : Type} (H : Host V Rust) (db : database V) (vbits : V -> list bool).

Notation row := (row V).

Definition obits (o : option V) : list bool :=
  match o with Some v => false :: vbits v | None => [true] end.

Definition ckey (cols : list string) (x : row) : positive :=
  hkey (map (fun c => obits (lookup x c)) cols).

Definition tkey (t : list V) : positive := hkey (map vbits t).

Definition rkey (r : row) : positive := hkey (map (fun p => vbits (snd p)) r).

(** Columns every row of [a] and of [b] has. *)
Definition common (a b : list row) : list string :=
  filter (fun c => forallb (fun x => mem c (dom x)) a && forallb (fun y => mem c (dom y)) b)
         (match a with x :: _ => dom x | [] => [] end).

Lemma common_dom a b c : In c (common a b) ->
  (forall x, In x a -> In c (dom x)) /\ (forall y, In y b -> In c (dom y)).
Proof.
  unfold common. rewrite filter_In, andb_true_iff, !forallb_forall. intros [_ [Ha Hb]].
  split; intros z Hz; apply mem_In; auto.
Qed.

Lemma lookup_in_dom (r : row) c : In c (dom r) -> exists v, lookup r c = Some v.
Proof.
  induction r as [|[k v] r IH]; simpl; [intros []|]. intros [<-|Hc].
  - rewrite String.eqb_refl. eauto.
  - destruct (String.eqb c k); eauto.
Qed.

(** ** Equivalences used by the deduplications *)

Lemma row_eqb_iff (x y : row) : row_eqb H x y = true <-> x = y.
Proof.
  split; [apply row_eqb_sound|]. intros ->. unfold row_eqb in *.
  induction y as [|[k v] y IH]; simpl; auto.
  apply andb_true_iff. split; [apply andb_true_iff; split; [apply String.eqb_refl|apply (v_eqb_refl H)]|exact IH].
Qed.

Lemma tuple_eqb_iff' (x y : list V) : tuple_eqb H x y = true <-> x = y.
Proof.
  split; [apply tuple_eqb_sound|]. intros ->. unfold tuple_eqb in *.
  induction y as [|v y IH]; simpl; auto.
  apply andb_true_iff. split; [apply (v_eqb_refl H)|exact IH].
Qed.

Definition fdedup_rows (l : list row) : list row := fdedup rkey (row_eqb H) l.

Lemma fdedup_rows_eq l : fdedup_rows l = dedup_rows H l.
Proof.
  apply fdedup_eq.
  - intros x y z E1 E2. apply row_eqb_iff in E1, E2. subst. apply row_eqb_iff. reflexivity.
  - intros x y E. apply row_eqb_iff in E. subst. reflexivity.
Qed.

Definition fdedup_tuples (l : list (list V)) : list (list V) := fdedup tkey (tuple_eqb H) l.

Lemma fdedup_tuples_eq l : fdedup_tuples l = dedup (tuple_eqb H) l.
Proof.
  apply fdedup_eq.
  - intros x y z E1 E2. apply tuple_eqb_iff' in E1, E2. subst. apply tuple_eqb_iff'. reflexivity.
  - intros x y E. apply tuple_eqb_iff' in E. subst. reflexivity.
Qed.

Definition fdedup_same (l : list row) : list row :=
  fdedup (ckey (match l with x :: _ => dom x | [] => [] end)) (same_rowb H) l.

Lemma fdedup_same_eq l : fdedup_same l = dedup_same H l.
Proof.
  unfold fdedup_same. rewrite fdedup_eq.
  - induction l as [|x l IH]; simpl; auto. rewrite IH. reflexivity.
  - intros x y z E1 E2. apply (same_rowb_spec H) in E1, E2. apply (same_rowb_spec H).
    intros n. rewrite E1. apply E2.
  - intros x y E. apply (same_rowb_spec H) in E. unfold ckey. f_equal.
    apply map_ext. intros c. rewrite E. reflexivity.
Qed.

Lemma flat_map_ext_in {A B} (f g : A -> list B) l :
  (forall x, In x l -> f x = g x) -> flat_map f l = flat_map g l.
Proof.
  induction l as [|x l IH]; simpl; intros E; auto. rewrite E by auto. rewrite IH; auto.
Qed.

Lemma filter_ext_in' {A} (f g : A -> bool) l :
  (forall x, In x l -> f x = g x) -> filter f l = filter g l.
Proof.
  induction l as [|x l IH]; simpl; intros E; auto. rewrite E by auto. rewrite IH; auto.
Qed.

(** Compatible rows agree on the common columns. *)
Lemma compatible_key a b x y :
  In x a -> In y b -> RA.compatible H x y = true -> ckey (common a b) y = ckey (common a b) x.
Proof.
  intros Hx Hy Ec. apply (RA.compatible_spec H) in Ec. unfold ckey. f_equal.
  apply map_ext_in. intros c Hc. destruct (common_dom a b c Hc) as [Ha Hb].
  destruct (lookup_in_dom x c (Ha x Hx)) as [v Ev].
  destruct (lookup_in_dom y c (Hb y Hy)) as [w Ew].
  rewrite Ev, Ew. rewrite (Ec c v w (Ha x Hx) Ev Ew). reflexivity.
Qed.

Lemma agree_key cols x y : RA.agree H cols x y = true -> ckey cols y = ckey cols x.
Proof.
  intros E. apply (RA.agree_spec H) in E. unfold ckey. f_equal.
  apply map_ext_in. intros c Hc. rewrite (E c Hc). reflexivity.
Qed.

(** ** The group *)

Definition gkey (h : row) (keys : list string) (x : row) : positive :=
  match key_of h keys x with Some k => tkey k | None => xH end.

Definition fast_group (h : row) (a : list row) (keys : list string) (aggs : list aggregate)
  : option (list row) :=
  let a' := fdedup_same a in
  ks <- mapM (key_of h keys) a' ;;
  let kvs := match keys with [] => [[]] | _ :: _ => fdedup_tuples ks end in
  let m := index (gkey h keys) a' in
  mapM (fun kv =>
          let ms := filter (fun x => match key_of h keys x with Some k => tuple_eqb H kv k | None => false end)
                           (bucket m (tkey kv)) in
          avs <- mapM (agg_row H h ms) aggs ;; Some (combine keys kv ++ combine (map agg_name aggs) avs)) kvs.

Lemma fast_group_eq h a keys aggs : fast_group h a keys aggs = group_interp H h a keys aggs.
Proof.
  unfold fast_group, group_interp. rewrite fdedup_same_eq.
  destruct (mapM (key_of h keys) (dedup_same H a)) as [ks|]; cbn [bind]; [|reflexivity].
  rewrite fdedup_tuples_eq. apply mapM_ext_in. intros kv _. rewrite filter_bucket; [reflexivity|].
  intros y _ T. unfold gkey. destruct (key_of h keys y) as [k|]; [|discriminate].
  apply tuple_eqb_iff' in T. subst. reflexivity.
Qed.

(** ** Operators *)

Definition fast_op (decls : list decl) (h : row) (L : list (string * list row)) (op : RA.operator V Rust)
  : option (list row) :=
  match op with
  | RA.Rename R m C =>
      cols <- assoc decls R ;; ts <- assoc db R ;; prep <- RA.rename_prep H cols h m C ;;
      Some (fdedup_rows (flat_map (fun t =>
              if RA.constants_hold H (snd prep) t
              then match RA.rename_row (fst prep) t with Some r => [r] | None => [] end
              else []) ts))
  | RA.NaturalJoin l r =>
      a <- assoc L l ;; b <- assoc L r ;;
      let C := common a b in
      let m := index (ckey C) b in
      Some (fdedup_rows (flat_map (fun x => flat_map (fun y =>
              if RA.compatible H x y then [merge x y] else []) (bucket m (ckey C x))) a))
  | RA.Semijoin l r =>
      a <- assoc L l ;; b <- assoc L r ;;
      let C := common a b in
      let m := index (ckey C) b in
      Some (filter (fun x => existsb (RA.compatible H x) (bucket m (ckey C x))) a)
  | RA.Project r keep =>
      a <- assoc L r ;; Some (fdedup_rows (map (fun x => restrict x keep) a))
  | RA.Bind r true y e _ =>
      a <- assoc L r ;;
      rs <- flat_mapM (fun x => vs <- rust_iter H e (env h x) ;; Some (map (update x y) vs)) a ;;
      Some (fdedup_rows rs)
  | RA.Union rs _ => xs <- flat_mapM (assoc L) rs ;; Some (fdedup_rows xs)
  | RA.Anti cols l r =>
      a <- assoc L l ;; b <- assoc L r ;;
      let m := index (ckey cols) b in
      Some (filter (fun x => negb (existsb (RA.agree H cols x) (bucket m (ckey cols x)))) a)
  | RA.Group s keys aggs => a <- assoc L s ;; fast_group h a keys aggs
  | _ => RA.interp_op H db decls h L op
  end.

Lemma fast_op_eq decls h L op : fast_op decls h L op = RA.interp_op H db decls h L op.
Proof.
  destruct op as [|R m C|l s|l s|s keep|s eqs cs|s e sc|s [|] y e sc|ns o|cols l s|s ks ags];
    cbn [fast_op RA.interp_op]; try reflexivity.
  - destruct (assoc decls R); [|reflexivity]. simpl. destruct (assoc db R); [|reflexivity]. simpl.
    destruct (RA.rename_prep H _ h m C); [|reflexivity]. simpl. rewrite fdedup_rows_eq. reflexivity.
  - destruct (assoc L l) as [a|]; [|reflexivity]. simpl. destruct (assoc L s) as [b|]; [|reflexivity]. simpl.
    rewrite fdedup_rows_eq. do 2 f_equal. apply flat_map_ext_in. intros x Hx.
    apply flat_map_bucket. intros y Hy G. destruct (RA.compatible H x y) eqn:Ec; [|contradiction].
    exact (compatible_key a b x y Hx Hy Ec).
  - destruct (assoc L l) as [a|]; [|reflexivity]. simpl. destruct (assoc L s) as [b|]; [|reflexivity]. simpl.
    f_equal. apply filter_ext_in'. intros x Hx. apply existsb_bucket. intros y Hy Ec.
    exact (compatible_key a b x y Hx Hy Ec).
  - destruct (assoc L s); [|reflexivity]. simpl. rewrite fdedup_rows_eq. reflexivity.
  - destruct (assoc L s); [|reflexivity]. simpl.
    destruct (flat_mapM _ _); [|reflexivity]. simpl. rewrite fdedup_rows_eq. reflexivity.
  - destruct (flat_mapM (assoc L) ns); [|reflexivity]. simpl. rewrite fdedup_rows_eq. reflexivity.
  - destruct (assoc L l) as [a|]; [|reflexivity]. simpl. destruct (assoc L s) as [b|]; [|reflexivity]. simpl.
    f_equal. apply filter_ext_in'. intros x Hx. f_equal. apply existsb_bucket. intros y Hy Ea.
    exact (agree_key cols x y Ea).
  - destruct (assoc L s); [|reflexivity]. simpl. apply fast_group_eq.
Qed.

Fixpoint fast_defs (decls : list decl) (h : row) (L : list (string * list row))
    (ds : list (string * RA.operator V Rust)) : option (list (string * list row)) :=
  match ds with
  | [] => Some L
  | (n, op) :: ds' => rs <- fast_op decls h L op ;; fast_defs decls h ((n, rs) :: L) ds'
  end.

Lemma fast_defs_eq decls h ds : forall L, fast_defs decls h L ds = RA.interp_defs H db decls h L ds.
Proof.
  induction ds as [|[n op] ds IH]; intros L; simpl; auto.
  rewrite fast_op_eq. destruct (RA.interp_op H db decls h L op); simpl; auto.
Qed.

Definition fast_answers (p : RA.plan V Rust) (params : row) : option (list (list V)) :=
  if db_wf (RA.p_decls p) db then
    hc <- captures_eval H params (RA.p_captures p) ;;
    if snd hc then
      L <- fast_defs (RA.p_decls p) (fst hc) [] (RA.p_defs p) ;;
      rs <- assoc L (RA.p_output p) ;;
      ts <- mapM (output (fst hc) (RA.p_head p)) rs ;;
      Some (fdedup_tuples ts)
    else Some []
  else None.

Theorem fast_answers_eq p params : fast_answers p params = RA.answers H db p params.
Proof.
  unfold fast_answers, RA.answers. destruct (db_wf (RA.p_decls p) db); auto.
  destruct (captures_eval H params (RA.p_captures p)) as [[h g]|]; simpl; auto.
  destruct g; auto. rewrite fast_defs_eq.
  destruct (RA.interp_defs H db (RA.p_decls p) h [] (RA.p_defs p)); simpl; auto.
  destruct (assoc _ (RA.p_output p)); simpl; auto.
  destruct (mapM _ _); simpl; auto. rewrite fdedup_tuples_eq. reflexivity.
Qed.

Theorem fast_answers_sound p params ts :
  fast_answers p params = Some ts -> forall t, In t ts <-> RA.answers_den H db p params t.
Proof. rewrite fast_answers_eq. apply RA.answers_sound. Qed.

End Fast.
