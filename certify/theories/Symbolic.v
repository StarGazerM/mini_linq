(** * Symbolic evaluation of RA′ into normal forms

    [sym_plan p] evaluates the definitions of an RA′ plan in DAG order and
    returns the normal form of its output relation.  Each operator becomes
    an operation on unions of disjuncts:

    - [rename] is one atom with one variable per declared column it reads
      ([ivar i] for column [i]) and its occurrence constants;
    - [join]/[semijoin] distribute over the unions and conjoin renamed-apart
      disjuncts with an identity per shared output name;
    - [project] narrows the heading (and keeps the dropped variables defined);
    - [select] adds identities and constraints over heading variables;
    - [guard]/[bind] add opaque Rust conditions whose free variables are
      read from the heading, or from the host when the row lacks them;
    - [union] concatenates; [anti] adds the negation of the right operand
      projected to the anti-join columns.

    [sym_plan_sound]: whenever [sym_plan p = Some N], the RA′ denotation of
    the output (ir_ra.tex:166-169, [RA.den_defs]) and [nf_den N] contain the
    same rows up to [req], for every database and host environment.  The
    only host premise used is free-variable preservation. *)

From Stdlib Require Import List String Bool Ascii.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational NF.
From MiniLinq Require RA.

Fixpoint unary (n : nat) : string :=
  match n with O => EmptyString | S n' => String "|"%char (unary n') end.

Lemma length_unary n : String.length (unary n) = n.
Proof. induction n; simpl; auto. Qed.

Definition ivar (i : nat) : string := String "a"%char (unary i).
Definition bvar : string := String "b"%char EmptyString.

Section Symbolic.
Context {V Rust : Type} (H : Host V Rust).

Notation disj := (disj V Rust).
Notation cond := (cond V Rust).
Notation operator := (RA.operator V Rust).

Definition nfenv := list (string * list disj).

Definition envmap (hd : list (string * string)) (e : Rust) : list (string * src) :=
  map (fun n => (n, match assoc hd n with Some v => SVar v | None => SHost end)) (rust_fv H e).

Definition add_conds (D : disj) (cs : list cond) : disj :=
  Disj (d_atoms D) (d_conds D ++ cs) (d_head D).

Definition proj_disj (keep : list string) (D : disj) : disj :=
  Disj (d_atoms D) (d_conds D ++ defs_of (d_head D)) (filter (fun p => mem (fst p) keep) (d_head D)).

Definition bind_disj (gen : bool) (y : string) (e : Rust) (D : disj) : disj :=
  let D' := subst_disj (tag "0") D in
  let env := envmap (d_head D') e in
  Disj (d_atoms D') (d_conds D' ++ [if gen then CFor bvar e env else CLet bvar e env])
       ((y, bvar) :: d_head D').

Definition anti_disj (cols : list string) (N : list disj) (D : disj) : disj :=
  add_conds D [CNeg (map (proj_disj cols) N) (map (fun k => (k, assoc (d_head D) k)) cols)].

(** A constraint over output names, rewritten over heading variables.  A
    name outside the heading makes the program unsupported ([None]). *)
Definition map_term (f : string -> option string) (t : term V Rust) : option (term V Rust) :=
  match t with
  | TVar x => v <- f x ;; Some (TVar v)
  | TLit c => Some (TLit c)
  | TClosed e => Some (TClosed e)
  end.

Fixpoint map_cons (f : string -> option string) (c : constraint V Rust) : option (constraint V Rust) :=
  match c with
  | Compare l op r => l' <- map_term f l ;; r' <- map_term f r ;; Some (Compare l' op r')
  | Between t lo hi =>
      t' <- map_term f t ;; lo' <- map_term f lo ;; hi' <- map_term f hi ;; Some (Between t' lo' hi')
  | Member t lits => t' <- map_term f t ;; Some (Member t' lits)
  | Or bs => bs' <- mapM (mapM (map_cons f)) bs ;; Some (Or bs')
  end.

(** [None]: unsupported; [Some None]: the identity is false on every row. *)
Definition map_eq (hd : list (string * string)) (e : equality V) : option (option cond) :=
  match assoc hd (eq_left e), eq_right e with
  | None, _ => Some None
  | Some v, ELit c => Some (Some (CLit v c))
  | Some v, EVar y => match assoc hd y with Some w => Some (Some (CEq v w)) | None => Some None end
  end.

Definition sel_disj (eqs : list (equality V)) (cs : list (constraint V Rust)) (D : disj) : option (list disj) :=
  es <- mapM (map_eq (d_head D)) eqs ;;
  cs' <- mapM (map_cons (fun x => assoc (d_head D) x)) cs ;;
  match mapM (fun o => o) es with
  | Some es' => Some [add_conds D (es' ++ map CCons cs')]
  | None => Some []
  end.

Definition rename_nf (decls : list decl) (R : string) (m : list (string * string))
    (C : list (string * term V Rust)) : option (list disj) :=
  cols <- assoc decls R ;;
  idx <- mapM (fun p => i <- RA.index_of (fst p) cols ;; Some (i, snd p)) m ;;
  cst <- mapM (fun p => i <- RA.index_of (fst p) cols ;; Some (i, snd p)) C ;;
  Some [Disj [Atom R (map (fun p => (fst p, ivar (fst p))) idx) cst] []
             (map (fun p => (snd p, ivar (fst p))) idx)].

Definition sym_op (decls : list decl) (NE : nfenv) (op : operator) : option (list disj) :=
  match op with
  | RA.Unit => Some [Disj [] [] []]
  | RA.Rename R m C => rename_nf decls R m C
  | RA.NaturalJoin l r =>
      N0 <- assoc NE l ;; N1 <- assoc NE r ;; Some (flat_map (fun D0 => map (join_disj D0) N1) N0)
  | RA.Semijoin l r =>
      N0 <- assoc NE l ;; N1 <- assoc NE r ;; Some (flat_map (fun D0 => map (semi_disj D0) N1) N0)
  | RA.Project r keep => N <- assoc NE r ;; Some (map (proj_disj keep) N)
  | RA.Select r eqs cs => N <- assoc NE r ;; flat_mapM (sel_disj eqs cs) N
  | RA.Guard r e _ =>
      N <- assoc NE r ;; Some (map (fun D => add_conds D [CTest e (envmap (d_head D) e)]) N)
  | RA.Bind r gen y e _ => N <- assoc NE r ;; Some (map (bind_disj gen y e) N)
  | RA.Union rs _ => flat_mapM (assoc NE) rs
  | RA.Anti cols l r => N0 <- assoc NE l ;; N1 <- assoc NE r ;; Some (map (anti_disj cols N1) N0)
  | RA.Group _ _ _ => None
  end.

Fixpoint sym_defs (decls : list decl) (NE : nfenv) (ds : list (string * operator)) : option nfenv :=
  match ds with
  | [] => Some NE
  | (n, op) :: ds' => N <- sym_op decls NE op ;; sym_defs decls ((n, N) :: NE) ds'
  end.

Definition sym_plan (p : RA.plan V Rust) : option (list disj) :=
  NE <- sym_defs (RA.p_decls p) [] (RA.p_defs p) ;; assoc NE (RA.p_output p).

(** ** Soundness *)

Context (db : database V) (h : row V).
Hypothesis Hfvp : FreeVariablePreservation H.

Notation row := (row V).
Notation nf_den := (nf_den H db h).
Notation disj_den := (disj_den H db h).
Notation dsat := (dsat H db h).
Notation cond_sat := (cond_sat H db h).

(** [A] and [N] contain the same rows up to [req]. *)
Definition rep (A : row -> Prop) (N : list disj) : Prop :=
  (forall r, A r -> nf_den N r) /\ (forall r, nf_den N r -> exists s, A s /\ req r s).

Lemma dsat_add_conds s D cs :
  dsat s (add_conds D cs) <-> dsat s D /\ forall c, In c cs -> cond_sat s c.
Proof.
  unfold dsat, add_conds. simpl. split.
  - intros [Ha Hc]. split; [split; auto; intros c Hin; apply Hc; apply in_app_iff; auto|].
    intros c Hin. apply Hc. apply in_app_iff. auto.
  - intros [[Ha Hc] He]. split; auto. intros c Hin. apply in_app_iff in Hin as [Hin|Hin]; auto.
Qed.

Lemma add_conds_den D cs r :
  disj_den (add_conds D cs) r <->
  exists s, dsat s D /\ (forall c, In c cs -> cond_sat s c) /\ hdef (d_head D) s /\
       forall x, lookup r x = hlook (d_head D) s x.
Proof.
  rewrite disj_den_iff. split.
  - intros [s [Hs [Hd Hl]]]. apply dsat_add_conds in Hs as [Hs Hc]. exists s. auto.
  - intros [s [Hs [Hc [Hd Hl]]]]. exists s. split; [apply dsat_add_conds; auto|auto].
Qed.

Lemma assoc_map_key {A} (f : string -> A) (l : list string) n :
  In n l -> assoc (map (fun k => (k, f k)) l) n = Some (f n).
Proof.
  induction l as [|m l IH]; simpl; [tauto|]. intros Hn.
  destruct (String.eqb n m) eqn:E.
  - apply String.eqb_eq in E. subst. reflexivity.
  - apply String.eqb_neq in E. destruct Hn as [->|Hn]; [congruence|]. auto.
Qed.

(** Rust payloads read the same environment from the row and from [envmap]. *)
Lemma envmap_env s hd e r :
  hdef hd s -> (forall x, lookup r x = hlook hd s x) ->
  forall n, In n (rust_fv H e) -> envf h s (envmap hd e) n = env h r n.
Proof.
  intros Hd Hl n Hn. unfold envf, envmap, env.
  rewrite (assoc_map_key (fun n => match assoc hd n with Some v => SVar v | None => SHost end) _ n Hn).
  rewrite Hl. unfold hlook, obind.
  destruct (assoc hd n) as [v|] eqn:A; auto.
  destruct (s v) eqn:Ev; auto. exfalso. apply (Hd (n, v)); [apply assoc_in; auto|exact Ev].
Qed.

Lemma rust_env s hd e r :
  hdef hd s -> (forall x, lookup r x = hlook hd s x) ->
  rust_value H e (envf h s (envmap hd e)) = rust_value H e (env h r) /\
  rust_test H e (envf h s (envmap hd e)) = rust_test H e (env h r) /\
  rust_iter H e (envf h s (envmap hd e)) = rust_iter H e (env h r).
Proof. intros Hd Hl. apply Hfvp. intros n Hn. apply envmap_env; auto. Qed.

(** ** Per-disjunct operators *)

Lemma guard_disj_iff D e r :
  disj_den (add_conds D [CTest e (envmap (d_head D) e)]) r <->
  disj_den D r /\ rust_test H e (env h r) = Some true.
Proof.
  rewrite add_conds_den, disj_den_iff. split.
  - intros [s [Hs [Hc [Hd Hl]]]]. split; [exists s; auto|].
    specialize (Hc _ (or_introl eq_refl)). simpl in Hc.
    rewrite <- (proj1 (proj2 (rust_env s _ e r Hd Hl))). exact Hc.
  - intros [[s [Hs [Hd Hl]]] Ht]. exists s. split; auto. split; [|auto].
    intros c [<-|[]]. simpl. rewrite (proj1 (proj2 (rust_env s _ e r Hd Hl))). exact Ht.
Qed.

Lemma proj_disj_iff keep D r :
  disj_den (proj_disj keep D) r <-> exists x, disj_den D x /\ req r (restrict x keep).
Proof.
  rewrite disj_den_iff. unfold proj_disj. split.
  - intros [s [[Ha Hc] [Hd Hl]]]. simpl in Ha, Hc, Hl.
    assert (HD : dsat s D) by (split; auto; intros c Hin; apply Hc; apply in_app_iff; auto).
    assert (Hdd : hdef (d_head D) s)
      by (apply (proj1 (defs_of_spec H db h s _)); intros c Hin; apply Hc; apply in_app_iff; auto).
    exists (mkrow (d_head D) s). split.
    + apply disj_den_iff. exists s. split; auto. split; auto. intros x. apply mkrow_lookup.
    + intros x. rewrite Hl, lookup_restrict, mkrow_lookup. unfold hlook. rewrite assoc_filter_fst.
      destruct (mem x keep); reflexivity.
  - intros [x [Hx E]]. apply disj_den_iff in Hx as [s [[Ha Hc] [Hd Hl]]]. exists s.
    split; [split|split]; simpl.
    + exact Ha.
    + intros c Hin. apply in_app_iff in Hin as [Hin|Hin]; auto.
      exact (proj2 (defs_of_spec H db h s _) Hd c Hin).
    + intros p Hp. apply filter_In in Hp as [Hp _]. apply Hd. auto.
    + intros y. rewrite E, lookup_restrict, Hl. unfold hlook. rewrite assoc_filter_fst.
      destruct (mem y keep); reflexivity.
Qed.

Lemma bind_disj_iff gen y e D r :
  disj_den (bind_disj gen y e D) r <->
  exists x w, disj_den D x /\
    (if gen then exists vs, rust_iter H e (env h x) = Some vs /\ In w vs
     else rust_value H e (env h x) = Some w) /\
    req r (update x y w).
Proof.
  unfold bind_disj. rewrite disj_den_iff. simpl. split.
  - intros [s [[Ha Hc] [Hd Hl]]]. simpl in Ha, Hc.
    assert (HD : dsat s (subst_disj (tag "0") D))
      by (split; auto; intros c Hin; apply Hc; apply in_app_iff; auto).
    assert (Hb : cond_sat s (if gen then CFor bvar e (envmap (d_head (subst_disj (tag "0") D)) e)
                             else CLet bvar e (envmap (d_head (subst_disj (tag "0") D)) e)))
      by (apply Hc; apply in_app_iff; right; left; reflexivity).
    assert (Hd0 : hdef (d_head (subst_disj (tag "0") D)) s) by (intros p Hp; apply Hd; right; auto).
    apply (proj1 (dsat_subst H db h Hfvp _ _ _)) in HD.
    assert (Hd0' : hdef (d_head D) (comp s (tag "0"))) by (apply (proj1 (hdef_subst _ _ _)); exact Hd0).
    set (x := mkrow (d_head D) (comp s (tag "0"))).
    assert (Hlx : forall k, lookup x k = hlook (d_head (subst_disj (tag "0") D)) s k).
    { intros k. unfold x. rewrite mkrow_lookup. simpl. rewrite hlook_subst. reflexivity. }
    pose proof (rust_env s _ e x Hd0 Hlx) as [Ev [Et Ei]].
    destruct gen; simpl in Hb.
    + destruct Hb as [vs [w [Evs [Hw Esw]]]]. exists x, w. split; [|split].
      * apply disj_den_iff. exists (comp s (tag "0")). split; auto. split; auto.
        intros k. unfold x. apply mkrow_lookup.
      * exists vs. rewrite <- Ei. auto.
      * intros k. rewrite Hl, lookup_update, Hlx. unfold hlook. simpl.
        destruct (String.eqb k y); simpl; [exact Esw|reflexivity].
    + destruct Hb as [w [Ew Esw]]. exists x, w. split; [|split].
      * apply disj_den_iff. exists (comp s (tag "0")). split; auto. split; auto.
        intros k. unfold x. apply mkrow_lookup.
      * rewrite <- Ev. auto.
      * intros k. rewrite Hl, lookup_update, Hlx. unfold hlook. simpl.
        destruct (String.eqb k y); simpl; [exact Esw|reflexivity].
  - intros [x [w [Hx [Hw E]]]]. apply disj_den_iff in Hx as [s0 [Hs0 [Hd0 Hl0]]].
    set (s := fun v => if String.eqb v bvar then Some w else untag "0" s0 v).
    assert (Es : sameval (comp s (tag "0")) s0) by (intros v; reflexivity).
    assert (HD : dsat s (subst_disj (tag "0") D)).
    { apply (proj2 (dsat_subst H db h Hfvp _ _ _)). apply (proj2 (dsat_ext H db h Hfvp _ _ _ Es)). exact Hs0. }
    assert (Hd : hdef (d_head (subst_disj (tag "0") D)) s).
    { apply (proj2 (hdef_subst _ _ _)). apply (proj2 (hdef_ext _ _ _ Es)). exact Hd0. }
    assert (Hlx : forall k, lookup x k = hlook (d_head (subst_disj (tag "0") D)) s k).
    { intros k. rewrite Hl0. simpl. rewrite hlook_subst. symmetry. apply hlook_ext. exact Es. }
    pose proof (rust_env s _ e x Hd Hlx) as [Ev [Et Ei]]. simpl in Ev, Et, Ei.
    exists s. destruct HD as [Ha Hc]. split; [split|split].
    + exact Ha.
    + intros c Hin. apply in_app_iff in Hin as [Hin|[<-|[]]]; auto.
      destruct gen; simpl.
      * destruct Hw as [vs [Evs Hin]]. exists vs, w. rewrite Ei. split; [auto|split; [auto|reflexivity]].
      * exists w. rewrite Ev. split; [auto|reflexivity].
    + intros p [<-|Hp]; [simpl; discriminate|]. apply Hd. auto.
    + intros k. rewrite E, lookup_update. unfold hlook. simpl.
      destruct (String.eqb k y); [reflexivity|]. apply Hlx.
Qed.

Lemma anti_disj_iff cols N D r :
  disj_den (anti_disj cols N D) r <->
  disj_den D r /\ ~ (exists y, nf_den N y /\ forall k, In k cols -> lookup r k = lookup y k).
Proof.
  unfold anti_disj. rewrite add_conds_den, disj_den_iff. split.
  - intros [s [Hs [Hc [Hd Hl]]]]. split; [exists s; auto|].
    specialize (Hc _ (or_introl eq_refl)). apply (cond_sat_neg H db h) in Hc.
    intros [y [Hy Hag]]. apply Hc. exists (restrict y cols). split.
    + destruct Hy as [D1 [HD1 Hy]]. exists (proj_disj cols D1). split; [apply in_map; auto|].
      apply proj_disj_iff. exists y. split; auto. apply req_refl.
    + intros k o Hk. apply in_map_iff in Hk as [k' [Ek Hk']]. inversion Ek; subst.
      rewrite lookup_restrict. apply mem_In in Hk'. rewrite Hk'. rewrite <- Hag by (apply mem_In; auto).
      rewrite Hl. reflexivity.
  - intros [[s [Hs [Hd Hl]]] Hn]. exists s. split; auto. split; [|auto].
    intros c [<-|[]]. apply (cond_sat_neg H db h). intros [y' [Hy' Hag]].
    destruct Hy' as [D' [HD' Hy']]. apply in_map_iff in HD' as [D1 [<- HD1]].
    apply proj_disj_iff in Hy' as [y [Hy E]]. apply Hn. exists y. split; [exists D1; auto|].
    intros k Hk. rewrite Hl.
    assert (Hp : In (k, assoc (d_head D) k) (map (fun k => (k, assoc (d_head D) k)) cols))
      by (apply in_map_iff; exists k; auto).
    specialize (Hag _ _ Hp). rewrite E, lookup_restrict in Hag.
    apply mem_In in Hk. rewrite Hk in Hag. unfold hlook. rewrite <- Hag. reflexivity.
Qed.

(** ** Selections *)

Lemma mapM_Forall2 {A B} (f : A -> option B) l l' :
  mapM f l = Some l' -> Forall2 (fun a b => f a = Some b) l l'.
Proof.
  revert l'. induction l as [|x l IH]; simpl; intros l' E; [inversion E; constructor|].
  apply bind_some in E as [y [Ey E]]. apply bind_some in E as [ys [Eys E]].
  inversion E; subst. constructor; auto.
Qed.

Lemma mapM_some_each {A B} (f : A -> option B) l :
  (forall a, In a l -> exists b, f a = Some b) -> exists l', mapM f l = Some l'.
Proof.
  induction l as [|x l IH]; simpl; intros Hf; [eauto|].
  destruct (Hf x (or_introl eq_refl)) as [y Ey]. rewrite Ey. simpl.
  destruct IH as [l' El']; [intros a Ha; apply Hf; auto|]. rewrite El'. simpl. eauto.
Qed.

Lemma any_P_Forall2 {A B} (R : A -> B -> Prop) (P : A -> Prop) (Q : B -> Prop) l l' :
  Forall2 R l l' -> (forall a b, In a l -> R a b -> (P a <-> Q b)) -> (any_P P l <-> any_P Q l').
Proof.
  induction 1 as [|a b l l' Hab Hl IH]; simpl; intros HPQ; [tauto|].
  rewrite (HPQ a b (or_introl eq_refl) Hab), IH; [tauto|]. intros; apply HPQ; auto.
Qed.

Lemma all_P_Forall2 {A B} (R : A -> B -> Prop) (P : A -> Prop) (Q : B -> Prop) l l' :
  Forall2 R l l' -> (forall a b, In a l -> R a b -> (P a <-> Q b)) -> (all_P P l <-> all_P Q l').
Proof.
  induction 1 as [|a b l l' Hab Hl IH]; simpl; intros HPQ; [tauto|].
  rewrite (HPQ a b (or_introl eq_refl) Hab), IH; [tauto|]. intros; apply HPQ; auto.
Qed.

Lemma constraint_den_cden r c : constraint_den H h r c <-> cden H h (lookup r) c.
Proof.
  induction c as [l op r'|t lo hi|t lits|bs IH] using constraint_ind'; simpl; try reflexivity.
  apply any_P_Forall2 with (R := eq); [clear IH; induction bs; constructor; auto|].
  intros b b' Hb <-. apply all_P_Forall2 with (R := eq); [clear; induction b; constructor; auto|].
  intros c c' Hc <-. exact (proj1 (Forall_forall _ _) (proj1 (Forall_forall _ _) IH b Hb) c Hc).
Qed.

Lemma map_term_spec f t t' s g :
  map_term f t = Some t' -> (forall x v, f x = Some v -> s v = g x) -> tval H h s t' = tval H h g t.
Proof.
  destruct t as [x|c|e]; simpl; intros E Hf.
  - destruct (f x) as [v|] eqn:Ex; simpl in E; inversion E; subst. simpl. apply Hf. auto.
  - inversion E; subst. reflexivity.
  - inversion E; subst. reflexivity.
Qed.

Lemma map_cons_spec f c : forall c' s g,
  map_cons f c = Some c' -> (forall x v, f x = Some v -> s v = g x) -> (cden H h s c' <-> cden H h g c).
Proof.
  induction c as [l op r|t lo hi|t lits|bs IH] using constraint_ind'; intros c' s g E Hf; simpl in E.
  - apply bind_some in E as [l' [El E]]. apply bind_some in E as [r' [Er E]]. inversion E; subst.
    simpl. rewrite (map_term_spec _ _ _ _ _ El Hf), (map_term_spec _ _ _ _ _ Er Hf). reflexivity.
  - apply bind_some in E as [t' [Et E]]. apply bind_some in E as [lo' [Elo E]].
    apply bind_some in E as [hi' [Ehi E]]. inversion E; subst. simpl.
    rewrite (map_term_spec _ _ _ _ _ Et Hf), (map_term_spec _ _ _ _ _ Elo Hf),
      (map_term_spec _ _ _ _ _ Ehi Hf). reflexivity.
  - apply bind_some in E as [t' [Et E]]. inversion E; subst. simpl.
    rewrite (map_term_spec _ _ _ _ _ Et Hf). reflexivity.
  - apply bind_some in E as [bs' [Ebs E]]. inversion E; subst. simpl.
    symmetry. apply any_P_Forall2 with (R := fun b b' => mapM (map_cons f) b = Some b');
      [apply mapM_Forall2; auto|].
    intros b b' Hb Eb. apply all_P_Forall2 with (R := fun c c' => map_cons f c = Some c');
      [apply mapM_Forall2; auto|].
    intros c c' Hc Ec. symmetry.
    exact (proj1 (Forall_forall _ _) (proj1 (Forall_forall _ _) IH b Hb) c Hc c' s g Ec Hf).
Qed.

Lemma map_eq_spec hd e o s r :
  map_eq hd e = Some o -> hdef hd s -> (forall x, lookup r x = hlook hd s x) ->
  match o with None => ~ equality_den r e | Some c => (cond_sat s c <-> equality_den r e) end.
Proof.
  unfold map_eq, equality_den. intros E Hd Hl.
  rewrite !Hl. unfold hlook, obind.
  destruct (assoc hd (eq_left e)) as [v|] eqn:A.
  - assert (Dv : s v <> None) by (apply (Hd (eq_left e, v)); apply assoc_in; auto).
    destruct (eq_right e) as [y|c] eqn:Er; simpl.
    + rewrite Hl. unfold hlook, obind.
      destruct (assoc hd y) as [w|] eqn:Ay; inversion E; subst.
      * assert (Dw : s w <> None) by (apply (Hd (y, w)); apply assoc_in; auto).
        simpl. split.
        -- intros Ew. destruct (s v) as [a|] eqn:Ea; [|contradiction]. exists a. auto.
        -- intros [a [E1 E2]]. congruence.
      * intros [a [_ E2]]. discriminate.
    + inversion E; subst. simpl. split.
      * intros Ec. exists c. auto.
      * intros [a [E1 E2]]. congruence.
  - inversion E; subst. intros [a [E1 _]]. discriminate.
Qed.

Lemma mapM_id_none {A} (l : list (option A)) : mapM (fun o => o) l = None -> In None l.
Proof.
  induction l as [|[a|] l IH]; simpl; [discriminate| |auto].
  destruct (mapM (fun o => o) l); simpl; [discriminate|]. intros _. auto.
Qed.

Lemma Forall2_in_r {A B} (R : A -> B -> Prop) l l' b :
  Forall2 R l l' -> In b l' -> exists a, In a l /\ R a b.
Proof.
  induction 1 as [|a b' l l' Hab Hl IH]; simpl; [tauto|].
  intros [<-|Hb]; [eauto|]. destruct (IH Hb) as [a' [Ha' R']]. eauto.
Qed.

Lemma Forall2_compose {A B C} (R : A -> B -> Prop) (S : B -> C -> Prop) l l' l'' :
  Forall2 R l l' -> Forall2 S l' l'' -> Forall2 (fun a c => exists b, R a b /\ S b c) l l''.
Proof.
  intros H1. revert l''. induction H1 as [|a b l l' Hab Hl IH]; intros l'' H2;
    inversion H2; subst; constructor; eauto.
Qed.

Lemma sel_disj_spec eqs cs D ds r :
  sel_disj eqs cs D = Some ds ->
  (nf_den ds r <-> disj_den D r /\ all_P (equality_den r) eqs /\ all_P (constraint_den H h r) cs).
Proof.
  unfold sel_disj. intros E.
  apply bind_some in E as [es [Ees E]]. apply bind_some in E as [cs' [Ecs E]].
  pose proof (mapM_Forall2 _ _ _ Ees) as Fes. pose proof (mapM_Forall2 _ _ _ Ecs) as Fcs.
  assert (Hcs : forall s, hdef (d_head D) s -> (forall x, lookup r x = hlook (d_head D) s x) ->
                  (all_P (constraint_den H h r) cs <-> all_P (cden H h s) cs')).
  { intros s Hd Hl. apply all_P_Forall2 with (R := fun c c' => map_cons (fun x => assoc (d_head D) x) c = Some c');
      auto.
    intros c c' _ Ec. rewrite constraint_den_cden. symmetry. apply (map_cons_spec _ _ _ _ _ Ec).
    intros x v Ax. rewrite Hl. unfold hlook. rewrite Ax. reflexivity. }
  destruct (mapM (fun o => o) es) as [es'|] eqn:Eid; inversion E; subst; clear E.
  - pose proof (Forall2_compose _ _ _ _ _ Fes (mapM_Forall2 _ _ _ Eid)) as F.
    assert (Heq : forall s, hdef (d_head D) s -> (forall x, lookup r x = hlook (d_head D) s x) ->
                    (all_P (equality_den r) eqs <-> all_P (cond_sat s) es')).
    { intros s Hd Hl. apply all_P_Forall2 with (R := fun a c => exists b, map_eq (d_head D) a = Some b /\ b = Some c);
        auto.
      intros e c _ [o [Eo ->]]. symmetry. exact (map_eq_spec _ _ _ s r Eo Hd Hl). }
    unfold nf_den. split.
    + intros [D' [[<-|[]] Hr]]. apply add_conds_den in Hr as [s [Hs [Hc [Hd Hl]]]].
      split; [apply disj_den_iff; exists s; auto|].
      rewrite (Heq s Hd Hl), (Hcs s Hd Hl), !all_P_iff. split.
      * intros c Hin. apply Hc. apply in_app_iff. auto.
      * intros c Hin. apply (Hc (CCons c)). apply in_app_iff. right. apply in_map. auto.
    + intros [Hr [He Hc]]. apply disj_den_iff in Hr as [s [Hs [Hd Hl]]].
      rewrite (Heq s Hd Hl), all_P_iff in He. rewrite (Hcs s Hd Hl), all_P_iff in Hc.
      exists (add_conds D (es' ++ map CCons cs')). split; [left; auto|].
      apply add_conds_den. exists s. split; auto. split; auto.
      intros c Hin. apply in_app_iff in Hin as [Hin|Hin]; auto.
      apply in_map_iff in Hin as [k [<- Hk]]. simpl. auto.
  - unfold nf_den. split; [intros [D' [[] _]]|].
    intros [Hr [He _]]. apply disj_den_iff in Hr as [s [Hs [Hd Hl]]].
    apply mapM_id_none in Eid. destruct (Forall2_in_r _ _ _ _ Fes Eid) as [e [Hin Ee]].
    pose proof (map_eq_spec _ _ _ s r Ee Hd Hl) as Hn. exfalso. apply Hn.
    rewrite all_P_iff in He. auto.
Qed.

(** ** Renames *)

Definition tuple_val (t : list V) : string -> option V :=
  fun w => match w with
           | String c u => if Ascii.eqb c "a"%char then nth_error t (String.length u) else None
           | EmptyString => None
           end.

Lemma tuple_val_ivar t i : tuple_val t (ivar i) = nth_error t i.
Proof. unfold tuple_val, ivar. simpl. rewrite length_unary. reflexivity. Qed.

Lemma rename_row_lookup idx (t : list V) (r : row) (s : string -> option V) :
  RA.rename_row idx t = Some r ->
  (forall p, In p idx -> s (ivar (fst p)) = nth_error t (fst p)) ->
  forall x, lookup r x = hlook (map (fun p => (snd p, ivar (fst p))) idx) s x.
Proof.
  revert r. induction idx as [|[i y] idx IH]; simpl; intros r E Hs x.
  - inversion E; subst. reflexivity.
  - unfold RA.rename_row in E. simpl in E.
    apply bind_some in E as [p [Ep E]]. apply bind_some in Ep as [w [Ew Ep]].
    injection Ep as Ep. subst p. apply bind_some in E as [r' [Er E]]. injection E as E. subst r.
    simpl. unfold hlook. simpl. destruct (String.eqb x y); simpl.
    + symmetry. etransitivity; [exact (Hs (i, y) (or_introl eq_refl))|]. exact Ew.
    + apply IH; auto.
Qed.

Lemma rename_row_some idx (t : list V) :
  (forall p, In p idx -> nth_error t (fst p) <> None) -> exists r, RA.rename_row idx t = Some r.
Proof.
  intros Hn. apply mapM_some_each. intros p Hp. cbv beta.
  destruct (nth_error t (fst p)) as [w|] eqn:E; [|exfalso; apply (Hn p Hp E)].
  exists (snd p, w). reflexivity.
Qed.

Lemma rename_row_each idx (t : list V) (r : row) p :
  RA.rename_row idx t = Some r -> In p idx -> nth_error t (fst p) <> None.
Proof.
  revert r. induction idx as [|q idx IH]; simpl; intros r E Hp; [destruct Hp|].
  unfold RA.rename_row in E. simpl in E.
  apply bind_some in E as [b [Eb E]]. apply bind_some in Eb as [w [Ew _]].
  apply bind_some in E as [r' [Er _]].
  destruct Hp as [<-|Hp]; [congruence|]. exact (IH r' Er Hp).
Qed.

Definition rename_den (decls : list decl) (R : string) (m : list (string * string))
    (C : list (string * term V Rust)) (r : row) : Prop :=
  exists cols ts prep, assoc decls R = Some cols /\ assoc db R = Some ts /\
    RA.rename_prep H cols h m C = Some prep /\
    exists t, In t ts /\ RA.constants_den (snd prep) t /\ RA.rename_row (fst prep) t = Some r.

Lemma rename_consts cols C cst :
  mapM (fun p => i <- RA.index_of (fst p) cols ;; Some (i, snd p)) C = Some cst ->
  forall t,
  (forall p, In p cst -> exists w, term_value H h [] (snd p) = Some w /\ nth_error t (fst p) = Some w) <->
  exists cs, mapM (fun p => i <- RA.index_of (fst p) cols ;; v <- term_value H h [] (snd p) ;; Some (i, v)) C
             = Some cs /\ RA.constants_den cs t.
Proof.
  revert cst. induction C as [|[c k] C IH]; simpl; intros cst E t.
  - inversion E; subst. split.
    + intros _. exists []. split; auto. intros p [].
    + intros _ p [].
  - destruct (RA.index_of c cols) as [i|] eqn:Ei; simpl in E; [|discriminate].
    apply bind_some in E as [cst' [Ecst E]]. injection E as E. subst cst.
    simpl. specialize (IH cst' Ecst t). split.
    + intros Hc. destruct (Hc (i, k) (or_introl eq_refl)) as [w [Ew Etw]]. simpl in Ew, Etw.
      rewrite Ew. simpl. destruct (proj1 IH (fun p Hp => Hc p (or_intror Hp))) as [cs [Ecs Hcs]].
      rewrite Ecs. simpl. exists ((i, w) :: cs). split; auto.
      intros p [<-|Hp]; auto.
    + intros [cs [Ecs Hcs]]. destruct (term_value H h [] k) as [v|] eqn:Ev; simpl in Ecs; [|discriminate].
      apply bind_some in Ecs as [cs' [Ecs' Ecs]]. injection Ecs as Ecs. subst cs.
      intros p [<-|Hp].
      * exists v. split; auto. apply (Hcs (i, v)). left. reflexivity.
      * apply (proj2 IH); auto. exists cs'. split; auto. intros q Hq. apply Hcs. right. auto.
Qed.

Lemma rename_nf_rep decls R m C N :
  rename_nf decls R m C = Some N -> rep (rename_den decls R m C) N.
Proof.
  unfold rename_nf, rename_den. intros E.
  apply bind_some in E as [cols [Ecols E]]. apply bind_some in E as [idx [Eidx E]].
  apply bind_some in E as [cst [Ecst E]]. inversion E; subst. clear E.
  split.
  - intros r [cols' [ts [prep [Ecols' [Ets [Eprep [t [Ht [Hc Er]]]]]]]]].
    rewrite Ecols in Ecols'. inversion Ecols'; subst.
    unfold RA.rename_prep in Eprep. rewrite Eidx in Eprep. simpl in Eprep.
    apply bind_some in Eprep as [cs [Ecs Eprep]]. inversion Eprep; subst. simpl in Hc, Er.
    exists (Disj [Atom R (map (fun p => (fst p, ivar (fst p))) idx) cst] []
                 (map (fun p => (snd p, ivar (fst p))) idx)).
    split; [left; reflexivity|]. simpl. exists (tuple_val t). split; [|split; [exact I|split]].
    + intros A [<-|[]]. exists ts. split; auto. exists t. split; auto. split.
      * intros p Hp. apply in_map_iff in Hp as [q [<- Hq]].
        destruct (nth_error t (fst q)) as [w|] eqn:Ew.
        -- exists w. split; [exact Ew|]. etransitivity; [apply tuple_val_ivar|exact Ew].
        -- exfalso. exact (rename_row_each _ _ _ _ Er Hq Ew).
      * apply (proj2 (rename_consts _ _ _ Ecst t)). eauto.
    + intros p Hp. apply in_map_iff in Hp as [q [<- Hq]].
      intros Ep. apply (rename_row_each _ _ _ _ Er Hq). rewrite <- Ep. symmetry. apply tuple_val_ivar.
    + apply (rename_row_lookup _ _ _ _ Er). intros p _. apply tuple_val_ivar.
  - intros r [D [[<-|[]] Hr]]. simpl in Hr. destruct Hr as [s [Ha [_ [Hd Hl]]]].
    destruct (Ha _ (or_introl eq_refl)) as [ts [Ets [t [Ht [Hargs Hconsts]]]]]. simpl in Ets, Hargs, Hconsts.
    destruct (proj1 (rename_consts _ _ _ Ecst t) Hconsts) as [cs [Ecs Hcs]].
    assert (Hsi : forall p, In p idx -> s (ivar (fst p)) = nth_error t (fst p)).
    { intros p Hp. destruct (Hargs (fst p, ivar (fst p))) as [w [Ew Esw]];
        [apply in_map_iff; exists p; auto|]. simpl in *. congruence. }
    destruct (rename_row_some idx t) as [r' Er'].
    { intros p Hp. destruct (Hargs (fst p, ivar (fst p))) as [w [Ew _]];
        [apply in_map_iff; exists p; auto|]. simpl in Ew. congruence. }
    exists r'. split.
    + exists cols, ts, (idx, cs). unfold RA.rename_prep. rewrite Eidx, Ecs. simpl.
      repeat split; auto. exists t. auto.
    + intros x. rewrite Hl. symmetry. exact (rename_row_lookup _ _ _ _ Er' Hsi x).
Qed.

(** ** Operators and definitions *)

Definition env_rep (E : list (string * (row -> Prop))) (NE : nfenv) : Prop :=
  forall n N, assoc NE n = Some N -> rep (RA.rel E n) N.

Lemma flat_mapM_in {A B} (f : A -> option (list B)) l out y :
  flat_mapM f l = Some out -> (In y out <-> exists a ys, In a l /\ f a = Some ys /\ In y ys).
Proof.
  intros E. eapply iff_trans.
  - apply (flat_mapM_spec f (fun a y => exists ys, f a = Some ys /\ In y ys)); [|exact E].
    apply Forall_forall. intros a _ ys Eys y'. split; [eauto|]. intros [ys' [E' H']]. congruence.
  - split; [intros [a [Ha [ys [Eys Hy]]]]; eauto|intros [a [ys [Ha [Eys Hy]]]]; eauto].
Qed.

Lemma flat_mapM_each {A B} (f : A -> option (list B)) l out a :
  flat_mapM f l = Some out -> In a l -> exists ys, f a = Some ys.
Proof.
  revert out. induction l as [|x l IH]; simpl; intros out E Ha; [destruct Ha|].
  apply bind_some in E as [ys [Eys E]]. apply bind_some in E as [zs [Ezs E]].
  destruct Ha as [<-|Ha]; eauto.
Qed.

Lemma rep_unit : rep (fun r => r = []) [Disj [] [] []].
Proof.
  split.
  - intros r ->. exists (Disj [] [] []). split; [left; auto|]. simpl.
    exists (fun _ => None). split; [intros A []|split; [exact I|split]]; [intros p []|reflexivity].
  - intros r [D [[<-|[]] Hr]]. simpl in Hr. destruct Hr as [s [_ [_ [_ Hl]]]].
    exists []. split; [reflexivity|]. intros x. rewrite Hl. reflexivity.
Qed.

Lemma sym_op_sound decls E NE op N :
  env_rep E NE -> sym_op decls NE op = Some N -> rep (RA.den_op H db decls h E op) N.
Proof.
  intros HE Eop.
  destruct op as [|R m C|l s|l s|s keep|s eqs cs|s e sc|s gen y e sc|ns o|cols l s|s ks ags];
    simpl in Eop; [| | | | | | | | | |discriminate].
  - inversion Eop; subst. exact rep_unit.
  - exact (rename_nf_rep decls R m C N Eop).
  - apply bind_some in Eop as [N0 [E0 Eop]]. apply bind_some in Eop as [N1 [E1 Eop]].
    inversion Eop; subst. destruct (HE _ _ E0) as [S0 C0]. destruct (HE _ _ E1) as [S1 C1].
    split.
    + intros r [x [y [Hx [Hy [Hc ->]]]]].
      destruct (S0 x Hx) as [D0 [HD0 Dx]]. destruct (S1 y Hy) as [D1 [HD1 Dy]].
      apply nf_den_flat_map. exists D0. split; auto. apply (proj2 (nf_den_map H db h (join_disj D0) _ _)). exists D1. split; auto.
      apply (join_disj_sound H db h Hfvp D0 D1 x y); auto; [|apply req_refl].
      intros k v w Ev Ew. eapply Hc; eauto. apply lookup_in_dom. congruence.
    + intros r Hr. apply nf_den_flat_map in Hr as [D0 [HD0 Hr]]. apply (proj1 (nf_den_map H db h (join_disj D0) _ r)) in Hr as [D1 [HD1 Hr]].
      apply (join_disj_complete H db h Hfvp) in Hr as [x [y [Hx [Hy [Hc Er]]]]].
      destruct (C0 x (ex_intro _ D0 (conj HD0 Hx))) as [x' [Hx' Ex]].
      destruct (C1 y (ex_intro _ D1 (conj HD1 Hy))) as [y' [Hy' Ey]].
      exists (merge x' y'). split.
      * exists x', y'. split; auto. split; auto. split; auto.
        intros k v w _ Ev Ew. apply (compat_req _ _ _ _ Hc Ex Ey k v w Ev Ew).
      * intros k. rewrite Er, !lookup_merge, Ex, Ey. reflexivity.
  - apply bind_some in Eop as [N0 [E0 Eop]]. apply bind_some in Eop as [N1 [E1 Eop]].
    inversion Eop; subst. destruct (HE _ _ E0) as [S0 C0]. destruct (HE _ _ E1) as [S1 C1].
    split.
    + intros r [Hr [y [Hy Hc]]].
      destruct (S0 r Hr) as [D0 [HD0 Dr]]. destruct (S1 y Hy) as [D1 [HD1 Dy]].
      apply nf_den_flat_map. exists D0. split; auto. apply (proj2 (nf_den_map H db h (semi_disj D0) _ _)). exists D1. split; auto.
      apply (semi_disj_sound H db h Hfvp D0 D1 r y); auto.
      intros k v w Ev Ew. eapply Hc; eauto. apply lookup_in_dom. congruence.
    + intros r Hr. apply nf_den_flat_map in Hr as [D0 [HD0 Hr]]. apply (proj1 (nf_den_map H db h (semi_disj D0) _ r)) in Hr as [D1 [HD1 Hr]].
      apply (semi_disj_complete H db h Hfvp) in Hr as [Hr [y [Hy Hc]]].
      destruct (C0 r (ex_intro _ D0 (conj HD0 Hr))) as [r' [Hr' Er]].
      destruct (C1 y (ex_intro _ D1 (conj HD1 Hy))) as [y' [Hy' Ey]].
      exists r'. split; auto. split; auto. exists y'. split; auto.
      intros k v w _ Ev Ew. apply (compat_req _ _ _ _ Hc Er Ey k v w Ev Ew).
  - apply bind_some in Eop as [N0 [E0 Eop]]. inversion Eop; subst.
    destruct (HE _ _ E0) as [S0 C0]. split.
    + intros r [x [Hx ->]]. destruct (S0 x Hx) as [D [HD Dx]].
      apply (proj2 (nf_den_map H db h (proj_disj keep) _ _)). exists D. split; auto. apply proj_disj_iff. exists x. split; auto. apply req_refl.
    + intros r Hr. apply (proj1 (nf_den_map H db h (proj_disj keep) _ r)) in Hr as [D [HD Hr]]. apply proj_disj_iff in Hr as [x [Hx Er]].
      destruct (C0 x (ex_intro _ D (conj HD Hx))) as [x' [Hx' Ex]].
      exists (restrict x' keep). split; [exists x'; auto|].
      intros k. rewrite Er, !lookup_restrict, Ex. reflexivity.
  - apply bind_some in Eop as [N0 [E0 Eop]]. destruct (HE _ _ E0) as [S0 C0]. split.
    + intros r [Hr [He Hc]]. destruct (S0 r Hr) as [D [HD Dr]].
      destruct (flat_mapM_each _ _ _ _ Eop HD) as [ds Eds].
      destruct (proj2 (sel_disj_spec _ _ _ _ r Eds) (conj Dr (conj He Hc))) as [D' [HD' Hr']].
      exists D'. split; auto. apply (flat_mapM_in _ _ _ _ Eop). exists D, ds. auto.
    + intros r [D' [HD' Hr']]. apply (flat_mapM_in _ _ _ _ Eop) in HD' as [D [ds [HD [Eds Hin]]]].
      destruct (proj1 (sel_disj_spec _ _ _ _ r Eds) (ex_intro _ D' (conj Hin Hr'))) as [Dr [He Hc]].
      destruct (C0 r (ex_intro _ D (conj HD Dr))) as [r' [Hr Er]].
      exists r'. split; auto. split; auto.
      assert (Hiff : forall P : row -> Prop, (forall a b, req a b -> P a -> P b) -> P r -> P r').
      { intros P HP Pr. eapply HP; eauto. }
      split.
      * rewrite all_P_iff in *. intros e Hin'. specialize (He e Hin').
        destruct He as [a [E1 E2]]. exists a. rewrite <- Er. split; auto.
        destruct (eq_right e); simpl in *; auto. rewrite <- Er. auto.
      * rewrite all_P_iff in *. intros c Hin'. specialize (Hc c Hin').
        apply constraint_den_cden in Hc. apply constraint_den_cden.
        apply (cden_ext H h (lookup r) (lookup r')); auto.
  - apply bind_some in Eop as [N0 [E0 Eop]]. inversion Eop; subst.
    destruct (HE _ _ E0) as [S0 C0]. split.
    + intros r [Hr Ht]. destruct (S0 r Hr) as [D [HD Dr]].
      apply (proj2 (nf_den_map H db h (fun D => add_conds D [CTest e (envmap (d_head D) e)]) _ _)). exists D. split; auto. apply guard_disj_iff. auto.
    + intros r Hr. apply (proj1 (nf_den_map H db h (fun D => add_conds D [CTest e (envmap (d_head D) e)]) _ r)) in Hr as [D [HD Hr]]. apply guard_disj_iff in Hr as [Dr Ht].
      destruct (C0 r (ex_intro _ D (conj HD Dr))) as [r' [Hr' Er]].
      exists r'. split; auto. split; auto.
      assert (A : agree_on (rust_fv H e) (env h r) (env h r'))
        by (intros n _; unfold env; rewrite Er; reflexivity).
      rewrite <- (proj1 (proj2 (Hfvp e _ _ A))). exact Ht.
  - apply bind_some in Eop as [N0 [E0 Eop]]. inversion Eop; subst.
    destruct (HE _ _ E0) as [S0 C0].
    assert (Henv : forall x x', req x x' ->
              rust_value H e (env h x) = rust_value H e (env h x') /\
              rust_test H e (env h x) = rust_test H e (env h x') /\
              rust_iter H e (env h x) = rust_iter H e (env h x')).
    { intros x x' Ex. apply Hfvp. intros n _. unfold env. rewrite Ex. reflexivity. }
    split.
    + destruct gen.
      * intros r [x [vs [v [Hx [Evs [Hv ->]]]]]]. destruct (S0 x Hx) as [D [HD Dx]].
        apply (proj2 (nf_den_map H db h (bind_disj true y e) _ _)). exists D. split; auto. apply bind_disj_iff. exists x, v.
        split; auto. split; [eauto|apply req_refl].
      * intros r [x [v [Hx [Ev ->]]]]. destruct (S0 x Hx) as [D [HD Dx]].
        apply (proj2 (nf_den_map H db h (bind_disj false y e) _ _)). exists D. split; auto. apply bind_disj_iff. exists x, v.
        split; auto. split; [auto|apply req_refl].
    + intros r Hr. apply (proj1 (nf_den_map H db h (bind_disj gen y e) _ r)) in Hr as [D [HD Hr]]. apply bind_disj_iff in Hr as [x [w [Dx [Hw Er]]]].
      destruct (C0 x (ex_intro _ D (conj HD Dx))) as [x' [Hx' Ex]].
      exists (update x' y w). split.
      * destruct (Henv x x' Ex) as [Ev [_ Ei]]. destruct gen.
        -- destruct Hw as [vs [Evs Hin]]. exists x', vs, w. rewrite <- Ei. auto.
        -- exists x', w. rewrite <- Ev. auto.
      * intros k. rewrite Er, !lookup_update, Ex. reflexivity.
  - split.
    + intros r Hr. apply any_P_iff in Hr as [n [Hn Hr]].
      destruct (flat_mapM_each _ _ _ _ Eop Hn) as [Nn En].
      destruct (proj1 (HE _ _ En) r Hr) as [D [HD Dr]].
      exists D. split; auto. apply (flat_mapM_in _ _ _ _ Eop). exists n, Nn. auto.
    + intros r [D [HD Dr]]. apply (flat_mapM_in _ _ _ _ Eop) in HD as [n [Nn [Hn [En HD]]]].
      destruct (proj2 (HE _ _ En) r (ex_intro _ D (conj HD Dr))) as [r' [Hr' Er]].
      exists r'. split; auto. apply any_P_iff. eauto.
  - apply bind_some in Eop as [N0 [E0 Eop]]. apply bind_some in Eop as [N1 [E1 Eop]].
    inversion Eop; subst. destruct (HE _ _ E0) as [S0 C0]. destruct (HE _ _ E1) as [S1 C1].
    split.
    + intros r [Hr Hn]. destruct (S0 r Hr) as [D [HD Dr]].
      apply (proj2 (nf_den_map H db h (anti_disj cols N1) _ _)). exists D. split; auto. apply anti_disj_iff. split; auto.
      intros [y [Hy Hag]]. destruct (C1 y Hy) as [y' [Hy' Ey]]. apply Hn. exists y'. split; auto.
      intros k Hk. rewrite Hag, Ey; auto.
    + intros r Hr. apply (proj1 (nf_den_map H db h (anti_disj cols N1) _ r)) in Hr as [D [HD Hr]]. apply anti_disj_iff in Hr as [Dr Hn].
      destruct (C0 r (ex_intro _ D (conj HD Dr))) as [r' [Hr' Er]].
      exists r'. split; auto. split; auto. intros [y [Hy Hag]]. apply Hn. exists y. split; auto.
      intros k Hk. rewrite Er. apply Hag. auto.
Qed.

Lemma sym_defs_sound decls ds : forall E NE NE',
  env_rep E NE -> sym_defs decls NE ds = Some NE' -> env_rep (RA.den_defs H db decls h E ds) NE'.
Proof.
  induction ds as [|[n op] ds IH]; intros E NE NE' HE Eds; simpl in *.
  - inversion Eds; subst. exact HE.
  - apply bind_some in Eds as [N [EN Eds]]. eapply IH; [|exact Eds].
    intros m Nm Em. unfold RA.rel. simpl in *. destruct (String.eqb m n).
    + inversion Em; subst. exact (sym_op_sound decls E NE op Nm HE EN).
    + exact (HE m Nm Em).
Qed.

Theorem sym_plan_sound p N :
  sym_plan p = Some N ->
  rep (RA.rel (RA.den_defs H db (RA.p_decls p) h [] (RA.p_defs p)) (RA.p_output p)) N.
Proof.
  unfold sym_plan. intros E. apply bind_some in E as [NE [ENE E]].
  assert (H0 : env_rep [] []) by (intros n N' En; discriminate).
  exact (sym_defs_sound _ _ _ _ _ H0 ENE _ _ E).
Qed.

End Symbolic.
