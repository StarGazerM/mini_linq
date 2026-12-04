(** * Validating Structures and the graded Sequence program

    - [base_check obs env] (Structures): the Physical program the stack
      carries is the observed [physical] boundary, up to the one Physical
      change a Structures pass may make: [pipe] to [let] on a host rename
      (catalog retention, languages/cq-lang-structures/src/lib.rs:1859-1956;
      every other change is refused by lib.rs:1814-1822).  The meaning of a
      Structures program is that of its Physical program
      (ir_structures.tex:736-740); modes are not part of it
      (ir_physical.tex:335-341), so [base_check_erase] gives equal erasures.
    - [seq_validate P F Q] (Sequence): every definition is in the certified
      fragment and stands for a Physical result ([Sequence.stands]), its
      row paths and lookups are those of its Physical operators, every
      [group] reads a distinct stream, the final definition stands for
      Physical's returned result, and the answer is duplicate-free (a
      distinct final stream whose rows the head determines, a recorded head
      dedup, or [consumer canonical], CTX-Consumer: BE-Output,
      backend_ir.tex:280-285).  A membership [compact] over a Physical
      [probe] streams its rows without the provider's non-key columns; the
      validator follows these dead columns and accepts only when no later
      reader reads one (backend_ir.tex "Membership compact over a probe").

    [seq_validate_sound]: for every database whose relations are sets of
    tuples of the declared widths, every parameter row and every printed
    answer list [ts] ([Sequence.seq_answers]), [t] is in [ts] iff [t] is a
    Physical answer of [P], and [ts] has no duplicates unless [P] records
    [consumer canonical]. *)

From Stdlib Require Import List String Bool Permutation Arith Lia.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational Group Sequence.
From MiniLinq Require RA Physical PhysicalKeys Validate.

Local Open Scope string_scope.

Section Validate.
Context {V Rust : Type} (H : Host V Rust).

Notation row := (row V).

(** ** Rows up to [row_same] *)

Lemma rs_refl (x : row) : row_same x x.
Proof. intros k. reflexivity. Qed.

Lemma rs_sym (x y : row) : row_same x y -> row_same y x.
Proof. intros E k. symmetry. apply E. Qed.

Lemma rs_trans (x y z : row) : row_same x y -> row_same y z -> row_same x z.
Proof. intros E1 E2 k. rewrite E1. apply E2. Qed.

Lemma env_same (h0 x x' : row) : row_same x x' -> forall n, env h0 x n = env h0 x' n.
Proof. intros E n. unfold env. rewrite E. reflexivity. Qed.

Lemma lookup_restrict (x : row) keep k :
  lookup (restrict x keep) k = if mem k keep then lookup x k else None.
Proof.
  unfold restrict. induction x as [|[y v] x IH]; simpl; [destruct (mem k keep); reflexivity|].
  destruct (mem y keep) eqn:My; simpl.
  - destruct (String.eqb k y) eqn:E; [apply String.eqb_eq in E; subst; rewrite My; reflexivity|exact IH].
  - rewrite IH. destruct (String.eqb k y) eqn:E; [|reflexivity]. apply String.eqb_eq in E. subst. rewrite My. reflexivity.
Qed.

Lemma lookup_update (x : row) z v k : lookup (update x z v) k = if String.eqb k z then Some v else lookup x k.
Proof.
  unfold update, remove_key. simpl. destruct (String.eqb k z) eqn:E; [reflexivity|].
  induction x as [|[y w] x IH]; simpl; [reflexivity|].
  destruct (String.eqb z y) eqn:Ezy; simpl.
  - apply String.eqb_eq in Ezy. subst. rewrite E. exact IH.
  - destruct (String.eqb k y); [reflexivity|exact IH].
Qed.

Lemma lookup_filter_out (y : row) (D : list string) k :
  lookup (filter (fun p => negb (mem (fst p) D)) y) k = if mem k D then None else lookup y k.
Proof.
  induction y as [|[b w] y IH]; simpl; [destruct (mem k D); reflexivity|].
  destruct (mem b D) eqn:Mb; simpl.
  - destruct (String.eqb k b) eqn:E; [apply String.eqb_eq in E; subst; rewrite Mb in IH |- *|]; exact IH.
  - destruct (String.eqb k b) eqn:E; [|exact IH]. apply String.eqb_eq in E. subst. rewrite Mb. reflexivity.
Qed.

Lemma lookup_merge (x y : row) k :
  lookup (merge x y) k = match lookup x k with Some v => Some v | None => lookup y k end.
Proof.
  unfold merge. rewrite lookup_app, lookup_filter_out.
  destruct (lookup x k) as [v|] eqn:Ex; [reflexivity|].
  destruct (mem k (dom x)) eqn:M; [|reflexivity].
  apply mem_In, PhysicalKeys.lookup_dom in M as [v Ev]. congruence.
Qed.

Lemma restrict_same (x x' : row) keep : row_same x x' -> row_same (restrict x keep) (restrict x' keep).
Proof. intros E k. rewrite !lookup_restrict, E. reflexivity. Qed.

Lemma update_same (x x' : row) z v : row_same x x' -> row_same (update x z v) (update x' z v).
Proof. intros E k. rewrite !lookup_update, E. reflexivity. Qed.

Lemma merge_same (x x' y y' : row) : row_same x x' -> row_same y y' -> row_same (merge x y) (merge x' y').
Proof. intros E1 E2 k. rewrite !lookup_merge, E1, E2. reflexivity. Qed.

Lemma has_heading_same hs (x x' : row) :
  row_same x x' -> PhysicalKeys.has_heading hs x -> PhysicalKeys.has_heading hs x'.
Proof.
  intros E Hx k. rewrite <- (Hx k), !PhysicalKeys.lookup_dom. split; intros [v Ev]; exists v; congruence.
Qed.

Lemma heading_lookup hs (x : row) k : PhysicalKeys.has_heading hs x -> ~ In k hs -> lookup x k = None.
Proof. intros Hx Hk. apply lookup_dom_none. intros D. apply Hk. apply Hx. exact D. Qed.

(** Two rows with the same heading are the same valuation when they agree on it. *)
Lemma same_on_heading hs (x y : row) :
  PhysicalKeys.has_heading hs x -> PhysicalKeys.has_heading hs y ->
  (forall k, In k hs -> lookup x k = lookup y k) -> row_same x y.
Proof.
  intros Hx Hy A k. destruct (in_dec string_dec k hs) as [Hk|Hk]; [auto|].
  rewrite (heading_lookup hs x k Hx Hk), (heading_lookup hs y k Hy Hk). reflexivity.
Qed.

Lemma agree_same K (x x' y y' : row) :
  row_same x x' -> row_same y y' -> RA.agree_den K x y -> RA.agree_den K x' y'.
Proof. intros E1 E2 A k Hk. rewrite <- E1, <- E2. apply A. exact Hk. Qed.

Lemma compatible_same (x x' y y' : row) :
  row_same x x' -> row_same y y' -> RA.compatible_den x y -> RA.compatible_den x' y'.
Proof.
  unfold RA.compatible_den. intros E1 E2 C k v w Hk Ev Ew. rewrite <- E1 in Ev. rewrite <- E2 in Ew.
  apply (C k v w); auto. apply PhysicalKeys.lookup_dom. eauto.
Qed.

(** ** Streams: support and distinctness *)

Lemma distinct_perm (l l' : list row) : Permutation l l' -> distinct l' -> distinct l.
Proof.
  unfold distinct. intros Pm D. induction Pm; auto.
  - inversion D as [|? ? Fx D']; subst. constructor; auto.
    rewrite Forall_forall in *. intros y Hy. apply Fx. eapply Permutation_in; [exact Pm|exact Hy].
  - inversion D as [|? ? Fx D']; subst. inversion D' as [|? ? Fy D'']; subst.
    rewrite Forall_forall in *. constructor; [|constructor; [|exact D'']].
    + apply Forall_forall. intros z [Ez|Hz]; [subst z; intros E; apply (Fx y (or_introl eq_refl)); apply rs_sym; exact E|apply Fy; exact Hz].
    + apply Forall_forall. intros z Hz. apply Fx. right. exact Hz.
Qed.

Lemma sup_eq_perm (l l' : list row) S : Permutation l l' -> sup_eq l' S -> sup_eq l S.
Proof.
  intros Pm [A B]. split.
  - intros y Hy. apply A. eapply Permutation_in; [exact Pm|exact Hy].
  - intros y Sy. destruct (B y Sy) as [y' [Hy' E]]. exists y'. split; auto.
    eapply Permutation_in; [apply Permutation_sym; exact Pm|exact Hy'].
Qed.

Lemma sup_eq_dedup (l0 l : list row) S : sup_eq l0 S -> dedup_of l0 l -> sup_eq l S.
Proof.
  intros [A B] [I [C _]]. split; [intros y Hy; apply A, I, Hy|].
  intros y Sy. destruct (B y Sy) as [y1 [H1 E1]]. destruct (C y1 H1) as [y2 [H2 E2]].
  exists y2. split; auto. exact (rs_trans _ _ _ E1 E2).
Qed.

Lemma sup_eq_iff (l : list row) S1 S2 : (forall y, S1 y <-> S2 y) -> sup_eq l S1 -> sup_eq l S2.
Proof. intros E [A B]. split; [intros y Hy; apply E; auto|intros y Sy; apply B, E, Sy]. Qed.

Lemma distinct_filter (f : row -> bool) l : distinct l -> distinct (filter f l).
Proof. apply fop_filter. Qed.

Lemma distinct_short (l : list row) : List.length l <= 1 -> distinct l.
Proof. intros L. destruct l as [|x [|y l]]; simpl in L; try lia; repeat constructor. Qed.

Lemma distinct_app (l1 l2 : list row) :
  distinct l1 -> distinct l2 -> (forall x y, In x l1 -> In y l2 -> ~ row_same x y) -> distinct (l1 ++ l2).
Proof.
  unfold distinct. induction 1 as [|a l1 Fa D1 IH]; simpl; intros D2 X; auto.
  constructor.
  - apply Forall_forall. intros y Hy. apply in_app_or in Hy as [Hy|Hy].
    + rewrite Forall_forall in Fa. apply Fa. exact Hy.
    + apply X; simpl; auto.
  - apply IH; [exact D2|intros x y Hx Hy; apply X; simpl; auto].
Qed.

(** A stream built by mapping each row of a distinct stream to a distinct
    list, where rows from different inputs are never the same valuation. *)
Lemma distinct_concat (l0 : list row) (ss : list (list row)) (R : row -> list row -> Prop) :
  Forall2 R l0 ss -> distinct l0 ->
  (forall x s, In x l0 -> R x s -> distinct s) ->
  (forall x x' s s' u u', In x l0 -> In x' l0 -> R x s -> R x' s' -> In u s -> In u' s' -> row_same u u' -> row_same x x') ->
  distinct (List.concat ss).
Proof.
  intros F. induction F as [|x s l0 ss Rxs F IH]; simpl; intros D Ds X; [constructor|].
  inversion D as [|? ? Fx D']; subst. apply distinct_app.
  - exact (Ds x s (or_introl eq_refl) Rxs).
  - apply IH; auto.
    + intros a t Ha Ra. exact (Ds a t (or_intror Ha) Ra).
    + intros a a' t t' u u' Ha Ha' Ra Ra' Hu Hu' E.
      exact (X a a' t t' u u' (or_intror Ha) (or_intror Ha') Ra Ra' Hu Hu' E).
  - intros u u' Hu Hu' E. apply in_concat in Hu' as [t' [Ht' Hu']].
    destruct (Forall2_in_r R l0 ss t' F Ht') as [x' [Hx' Rx']].
    rewrite Forall_forall in Fx. apply (Fx x' Hx').
    exact (X x x' s t' u u' (or_introl eq_refl) (or_intror Hx') Rxs Rx' Hu Hu' E).
Qed.

Lemma distinct_map (g : row -> row) (l : list row) :
  distinct l -> (forall x y, In x l -> In y l -> row_same (g x) (g y) -> row_same x y) -> distinct (map g l).
Proof.
  unfold distinct. induction 1 as [|a l Fa D IH]; simpl; intros Inj; [constructor|].
  constructor.
  - apply Forall_forall. intros u Hu. apply in_map_iff in Hu as [y [<- Hy]].
    rewrite Forall_forall in Fa. intros E. apply (Fa y Hy). apply Inj; auto.
  - apply IH. intros x y Hx Hy. apply Inj; auto.
Qed.

Lemma in_flat_map_iff {A B} (f : A -> list B) l y : In y (flat_map f l) <-> exists x, In x l /\ In y (f x).
Proof. apply in_flat_map. Qed.

(** ** Static facts of the Physical program *)

Definition operands (op : RA.operator V Rust) : list string :=
  match op with
  | RA.Unit | RA.Rename _ _ _ => []
  | RA.NaturalJoin l r | RA.Semijoin l r | RA.Anti _ l r => [l; r]
  | RA.Project s _ | RA.Select s _ _ | RA.Guard s _ _ | RA.Bind s _ _ _ _ | RA.Group s _ _ => [s]
  | RA.Union rs _ => rs
  end.

(** Names are defined once, and every operand is defined before its reader. *)
Fixpoint scoped (A : list string) (ds : list (string * RA.operator V Rust)) : bool :=
  match ds with
  | [] => true
  | (n, op) :: ds' => forallb (fun a => mem a A) (operands op) && negb (mem n A) && scoped (n :: A) ds'
  end.

Section Den.
Context (db : database V) (decls : list decl) (h : row).

Lemma den_op_ext E1 E2 op r :
  (forall n, In n (operands op) -> forall r, RA.rel E1 n r <-> RA.rel E2 n r) ->
  RA.den_op H db decls h E1 op r <-> RA.den_op H db decls h E2 op r.
Proof.
  intros R. destruct op as [|R0 m C|l s|l s|s keep|s eqs cs|s e sc|s [|] y e sc|ns o|cols l s|s ks ags];
    cbn [RA.den_op operands] in *; try reflexivity.
  - setoid_rewrite (R l (or_introl eq_refl)). setoid_rewrite (R s (or_intror (or_introl eq_refl))). reflexivity.
  - setoid_rewrite (R l (or_introl eq_refl)). setoid_rewrite (R s (or_intror (or_introl eq_refl))). reflexivity.
  - setoid_rewrite (R s (or_introl eq_refl)). reflexivity.
  - rewrite (R s (or_introl eq_refl)). reflexivity.
  - rewrite (R s (or_introl eq_refl)). reflexivity.
  - setoid_rewrite (R s (or_introl eq_refl)). reflexivity.
  - setoid_rewrite (R s (or_introl eq_refl)). reflexivity.
  - rewrite !any_P_iff. split; intros [n [Hn Hr]]; exists n; split; auto; apply (R n Hn); exact Hr.
  - setoid_rewrite (R l (or_introl eq_refl)). setoid_rewrite (R s (or_intror (or_introl eq_refl))). reflexivity.
  - unfold group_den. setoid_rewrite (R s (or_introl eq_refl)). reflexivity.
Qed.

Lemma rel_cons_ne (E : list (string * (row -> Prop))) n P a r : a <> n -> RA.rel ((n, P) :: E) a r <-> RA.rel E a r.
Proof. intros Ne. unfold RA.rel. simpl. destruct (String.eqb a n) eqn:Ea; [apply String.eqb_eq in Ea; contradiction|reflexivity]. Qed.

Lemma scoped_fix ds : forall E A,
  scoped A ds = true ->
  (forall m op, In (m, op) ds -> forall r, RA.rel (RA.den_defs H db decls h E ds) m r <->
                                     RA.den_op H db decls h (RA.den_defs H db decls h E ds) op r) /\
  (forall a, ~ In a (map fst ds) -> forall r, RA.rel (RA.den_defs H db decls h E ds) a r <-> RA.rel E a r) /\
  (forall a, In a A -> ~ In a (map fst ds)) /\ NoDup (map fst ds).
Proof.
  induction ds as [|[n op] ds IH]; simpl; intros E A Sc.
  - split; [tauto|]. split; [tauto|]. split; [tauto|constructor].
  - apply andb_true_iff in Sc as [Sc Sc']. apply andb_true_iff in Sc as [Sop Sn].
    rewrite negb_true_iff in Sn.
    destruct (IH ((n, RA.den_op H db decls h E op) :: E) (n :: A) Sc') as [Fix [Out [Dis ND]]].
    assert (Nn : ~ In n (map fst ds)) by (apply Dis; left; reflexivity).
    split; [|split; [|split]].
    + intros m o [Eq|Hin] r.
      * inversion Eq; subst. rewrite (Out m Nn r). unfold RA.rel at 1. simpl. rewrite String.eqb_refl.
        apply den_op_ext. intros a Ha r'. rewrite forallb_forall in Sop. specialize (Sop a Ha). apply mem_In in Sop.
        assert (Na : ~ In a (map fst ds)) by (apply Dis; right; exact Sop).
        rewrite (Out a Na r'). symmetry. apply rel_cons_ne. intros ->. rewrite (proj2 (mem_In m A) Sop) in Sn. discriminate.
      * exact (Fix m o Hin r).
    + intros a Ha r. rewrite (Out a (fun Hin => Ha (or_intror Hin)) r). apply rel_cons_ne. intros ->. apply Ha. left. reflexivity.
    + intros a Ha [Ea|Hin].
      * subst a. rewrite (proj2 (mem_In n A) Ha) in Sn. discriminate.
      * exact (Dis a (or_intror Ha) Hin).
    + constructor; auto.
Qed.

(** Headings derived in definition order ([PhysicalKeys.heading_op]). *)
Fixpoint heads (Hs : list (string * list string)) (ds : list (string * RA.operator V Rust))
  : option (list (string * list string)) :=
  match ds with
  | [] => Some Hs
  | (n, op) :: ds' => hd <- PhysicalKeys.heading_op Hs op ;; heads ((n, hd) :: Hs) ds'
  end.

Lemma heads_sound ds : forall Hs E Hs',
  PhysicalKeys.env_hd Hs E -> heads Hs ds = Some Hs' -> PhysicalKeys.env_hd Hs' (RA.den_defs H db decls h E ds).
Proof.
  induction ds as [|[n op] ds IH]; simpl; intros Hs E Hs' HE Eh; [inversion Eh; subst; exact HE|].
  apply bind_some in Eh as [hd [Ehd Eh]]. apply (IH ((n, hd) :: Hs) ((n, RA.den_op H db decls h E op) :: E)); [|exact Eh].
  constructor; [|exact HE]. split; [reflexivity|]. intros r. simpl. exact (PhysicalKeys.heading_sound_op H db decls h Hs E op hd r HE Ehd).
Qed.

End Den.

Lemma find_unique {A} (f : A -> string) (l : list A) d :
  NoDup (map f l) -> In d l -> find (fun x => String.eqb (f x) (f d)) l = Some d.
Proof.
  induction l as [|a l IH]; simpl; intros ND Hd; [destruct Hd|].
  inversion ND as [|? ? Na ND']; subst.
  destruct Hd as [<-|Hd]; [rewrite String.eqb_refl; reflexivity|].
  destruct (String.eqb (f a) (f d)) eqn:E.
  - apply String.eqb_eq in E. exfalso. apply Na. rewrite E. apply in_map. exact Hd.
  - apply IH; auto.
Qed.

Lemma last_default {A} (a : A) l d d' : last (a :: l) d = last (a :: l) d'.
Proof. revert a. induction l as [|b l IH]; intros a; [reflexivity|]. exact (IH b). Qed.

Lemma last_cons {A} (a : A) l d : last (a :: l) d = last l a.
Proof. destruct l as [|b l]; [reflexivity|]. exact (last_default b l d a). Qed.

(** ** The meaning, from the Physical program's facts *)

Section Sem.
Context (Hfvp : FreeVariablePreservation H).
Context (db : database V) (P : Physical.program V Rust) (F : sfacts) (h : row).
Context (Hs : list (string * list string)).
Hypothesis Hsc : scoped [] (RA.p_defs (Physical.erase P)) = true.
Hypothesis Hhd : heads [] (RA.p_defs (Physical.erase P)) = Some Hs.

Notation penv := (penv H db P h).
Notation prel := (prel H db P h).
Notation pdef := (pdef P).
Notation pop := (pop P).
Notation rowfn := (rowfn H db P h).

Lemma pdefs_eq : RA.p_defs (Physical.erase P) =
  map (fun d => (Physical.d_name d, Physical.erase_op (Physical.d_op d))) (Physical.ph_defs P).
Proof. reflexivity. Qed.

Lemma penv_hd : PhysicalKeys.env_hd Hs penv.
Proof. exact (heads_sound db (Physical.ph_decls P) h _ [] [] Hs (Forall2_nil _) Hhd). Qed.

Lemma prel_hd r hs z : assoc Hs r = Some hs -> prel r z -> PhysicalKeys.has_heading hs z.
Proof. intros E Hz. exact (PhysicalKeys.rel_hd Hs penv r hs z penv_hd E Hz). Qed.

Lemma names_nodup : NoDup (map Physical.d_name (Physical.ph_defs P)).
Proof.
  destruct (scoped_fix db (Physical.ph_decls P) h _ [] [] Hsc) as [_ [_ [_ ND]]].
  rewrite pdefs_eq, map_map in ND. exact ND.
Qed.

Lemma pdef_some r d : pdef r = Some d -> In d (Physical.ph_defs P) /\ Physical.d_name d = r.
Proof. unfold Sequence.pdef. intros E. apply find_some in E as [Hin E]. apply String.eqb_eq in E. auto. Qed.

Lemma pdef_of d : In d (Physical.ph_defs P) -> pdef (Physical.d_name d) = Some d.
Proof. intros Hd. exact (find_unique Physical.d_name _ d names_nodup Hd). Qed.

Lemma prel_fix r d z : pdef r = Some d -> prel r z <-> RA.den_op H db (Physical.ph_decls P) h penv (Physical.erase_op (Physical.d_op d)) z.
Proof.
  intros E. apply pdef_some in E as [Hin <-].
  destruct (scoped_fix db (Physical.ph_decls P) h _ [] [] Hsc) as [Fix _].
  apply (Fix (Physical.d_name d)). rewrite pdefs_eq. apply in_map_iff. exists d. auto.
Qed.

Lemma pop_def r o : pop r = Some o -> exists d, pdef r = Some d /\ Physical.d_op d = o.
Proof. unfold Sequence.pop. destruct (Sequence.pdef P r) as [d|]; simpl; intros E; inversion E; eauto. Qed.

Lemma prel_op r o z : pop r = Some o -> prel r z <-> RA.den_op H db (Physical.ph_decls P) h penv (Physical.erase_op o) z.
Proof. intros E. destruct (pop_def r o E) as [d [Ed <-]]. apply prel_fix. exact Ed. Qed.

(** *** Row functions *)

Lemma rowfn_den o s z :
  path_input o = Some s ->
  RA.den_op H db (Physical.ph_decls P) h penv (Physical.erase_op o) z <->
  exists x, prel s x /\ rowfn (Physical.erase_op o) x z.
Proof.
  destruct o as [| |c s' eqs cs|s' e sc|s' [|] y e sc|s' keep| | |c K s' b|c K s' b| |]; simpl; intros E; inversion E; subst;
    unfold Sequence.prel; cbn [RA.den_op].
  - split; [intros [Hz C]; exists z; auto|intros [x [Hx [-> C]]]; auto].
  - split; [intros [Hz C]; exists z; auto|intros [x [Hx [-> C]]]; auto].
  - split; [intros [x [vs [v [Hx R]]]]; exists x; split; [exact Hx|exists vs, v; exact R]|intros [x [Hx [vs [v R]]]]; exists x, vs, v; auto].
  - split; [intros [x [v [Hx R]]]; exists x; split; [exact Hx|exists v; exact R]|intros [x [Hx [v R]]]; exists x, v; auto].
  - split; [intros [x [Hx R]]; exists x; auto|intros [x [Hx R]]; exists x; auto].
  - split; [intros [Hz C]; exists z; auto|intros [x [Hx [-> C]]]; auto].
  - split; [intros [Hz C]; exists z; auto|intros [x [Hx [-> C]]]; auto].
Qed.

Lemma term_value_same (x x' : row) t : row_same x x' -> term_value H h x t = term_value H h x' t.
Proof. intros E. destruct t; simpl; auto. Qed.

Lemma constraint_den_same (x x' : row) c : row_same x x' -> constraint_den H h x c -> constraint_den H h x' c.
Proof.
  intros E. induction c as [l op r|t lo hi|t lits|bs IH] using constraint_ind'; simpl; rewrite ?(term_value_same x x' _ E); auto.
  rewrite !any_P_iff. intros [cs [Hcs A]]. exists cs. split; auto. rewrite all_P_iff in *. intros c Hc.
  rewrite Forall_forall in IH. specialize (IH cs Hcs). rewrite Forall_forall in IH. apply IH; auto.
Qed.

Lemma equality_den_same (x x' : row) e : row_same x x' -> equality_den x e -> equality_den x' e.
Proof.
  intros E [a [Ea Eb]]. exists a. rewrite <- E. split; auto. destruct (eq_right e); simpl in *; auto. rewrite <- E. exact Eb.
Qed.

Lemma fvp_same (x x' : row) e : row_same x x' ->
  rust_value H e (env h x) = rust_value H e (env h x') /\ rust_test H e (env h x) = rust_test H e (env h x') /\
  rust_iter H e (env h x) = rust_iter H e (env h x').
Proof. intros E. apply Hfvp. intros n _. unfold env. rewrite E. reflexivity. Qed.

Lemma rowfn_same op (x x' y : row) : row_same x x' -> rowfn op x y -> exists y', rowfn op x' y' /\ row_same y y'.
Proof.
  intros E.
  destruct op as [| | |s b|s keep|s eqs cs|s e sc|s [|] z e sc| |cols s b|]; simpl; try tauto;
    try destruct (fvp_same x x' e E) as [Fv [Ft Fi]].
  - intros [-> [w [Hw C]]]. exists x'. split; [|exact E]. split; [reflexivity|].
    exists w. split; [exact Hw|exact (compatible_same x x' w w E (rs_refl w) C)].
  - intros ->. exists (restrict x' keep). split; auto. apply restrict_same. exact E.
  - intros [-> [Ae Ac]]. exists x'. split; [|exact E]. split; [reflexivity|].
    rewrite all_P_iff in Ae. rewrite all_P_iff in Ac. split; apply all_P_iff.
    + intros q Hq. apply (equality_den_same x x'); auto.
    + intros q Hq. apply (constraint_den_same x x'); auto.
  - intros [-> T]. exists x'. split; [|exact E]. split; [reflexivity|]. rewrite <- Ft. exact T.
  - intros [vs [v [Ev [Hv ->]]]]. exists (update x' z v). split; [|apply update_same; exact E].
    exists vs, v. rewrite <- Fi. auto.
  - intros [v [Ev ->]]. exists (update x' z v). split; [|apply update_same; exact E].
    exists v. rewrite <- Fv. auto.
  - intros [-> N]. exists x'. split; [|exact E]. split; [reflexivity|].
    intros [w [Hw A]]. apply N. exists w. split; [exact Hw|exact (agree_same cols x' x w w (rs_sym _ _ E) (rs_refl w) A)].
Qed.

(** *** Dead columns

    A stream may lack columns of the Physical result it stands for.  A
    membership [compact r (lookup b [K] t)] over a Physical [probe] streams
    the rows of [t] that have a partner, while [r] also has the provider's
    columns outside [K] (backend_ir.tex "Membership compact over a probe").
    The validator follows the columns a stream has dropped, its dead columns
    [X]: [view s X] is the set of rows of [s] without [X], up to [row_same].
    A consumer is accepted only when it reads no column of [X]. *)

Definition drop (X : list string) (z : row) : row := filter (fun p => negb (mem (fst p) X)) z.

Lemma lookup_drop X (z : row) k : lookup (drop X z) k = if mem k X then None else lookup z k.
Proof. apply lookup_filter_out. Qed.

Definition view (s : string) (X : list string) (y : row) : Prop := exists z, prel s z /\ row_same y (drop X z).

Definition disjoint (A B : list string) : bool := forallb (fun k => negb (mem k B)) A.

Lemma disjoint_spec A B k : disjoint A B = true -> In k A -> mem k B = false.
Proof. unfold disjoint. rewrite forallb_forall. intros D Hk. apply negb_true_iff. exact (D k Hk). Qed.

Lemma mem_false k X : mem k X = false <-> ~ In k X.
Proof.
  split; intros E.
  - intros Hk. apply mem_In in Hk. congruence.
  - destruct (mem k X) eqn:M; [apply mem_In in M; contradiction|reflexivity].
Qed.

Lemma mem_app_or k A B : mem k (A ++ B) = mem k A || mem k B.
Proof. unfold mem. apply existsb_app. Qed.

Lemma view_of s X z : prel s z -> view s X (drop X z).
Proof. intros Hz. exists z. split; [exact Hz|apply rs_refl]. Qed.

Lemma view_same s X (y y' : row) : row_same y y' -> view s X y -> view s X y'.
Proof. intros E [z [Hz Ez]]. exists z. split; [exact Hz|exact (rs_trans _ _ _ (rs_sym _ _ E) Ez)]. Qed.

Lemma drop_nil (z : row) : row_same z (drop [] z).
Proof. intros k. rewrite lookup_drop. reflexivity. Qed.

Lemma sup_eq_view_nil (l : list row) s : sup_eq l (prel s) -> sup_eq l (view s []).
Proof.
  intros [A B]. split.
  - intros y Hy. exists y. split; [apply A; exact Hy|apply drop_nil].
  - intros y [z [Hz E]]. destruct (B z Hz) as [y' [Hy' E']]. exists y'. split; [exact Hy'|].
    exact (rs_trans _ _ _ E (rs_trans _ _ _ (rs_sym _ _ (drop_nil z)) E')).
Qed.

Lemma view_lookup X (y z : row) : row_same y (drop X z) -> forall k, mem k X = false -> lookup y k = lookup z k.
Proof. intros E k Hk. rewrite E, lookup_drop, Hk. reflexivity. Qed.

(** The rows of [view s X] have the heading of [s] without [X]. *)
Lemma view_heading s hs X (y : row) : assoc Hs s = Some hs -> view s X y ->
  PhysicalKeys.has_heading (filter (fun k => negb (mem k X)) hs) y.
Proof.
  intros Ehs [z [Hz E]] k. pose proof (prel_hd s hs z Ehs Hz) as Hh.
  rewrite filter_In, negb_true_iff, <- (Hh k), !PhysicalKeys.lookup_dom.
  destruct (mem k X) eqn:M.
  - assert (N : lookup y k = None) by (rewrite E, lookup_drop, M; reflexivity).
    rewrite N. split; [intros [v Ev]; discriminate|intros [_ Fm]; discriminate].
  - rewrite (view_lookup X y z E k M). split; [intros Hv; split; [exact Hv|reflexivity]|intros [Hv _]; exact Hv].
Qed.

Lemma view_has s hs X (y : row) k : assoc Hs s = Some hs -> view s X y -> In k hs -> mem k X = false ->
  exists v, lookup y k = Some v.
Proof.
  intros Ehs Vy Hk M. apply PhysicalKeys.lookup_dom. apply (view_heading s hs X y Ehs Vy).
  apply filter_In. split; [exact Hk|]. rewrite M. reflexivity.
Qed.

Lemma view_in_heading s hs X (y : row) k v : assoc Hs s = Some hs -> view s X y -> lookup y k = Some v ->
  In k hs /\ mem k X = false.
Proof.
  intros Ehs Vy E. assert (D : In k (dom y)) by (apply PhysicalKeys.lookup_dom; eauto).
  apply (view_heading s hs X y Ehs Vy), filter_In in D as [D M]. apply negb_true_iff in M. auto.
Qed.

Lemma same_on_view s hs X (x x' : row) : assoc Hs s = Some hs -> view s X x -> view s X x' ->
  (forall k, In k hs -> mem k X = false -> lookup x k = lookup x' k) -> row_same x x'.
Proof.
  intros Ehs Vx Vx' A.
  apply (same_on_heading _ x x' (view_heading s hs X x Ehs Vx) (view_heading s hs X x' Ehs Vx')).
  intros k Hk. apply filter_In in Hk as [Hk N]. apply negb_true_iff in N. exact (A k Hk N).
Qed.

(** Only the dead columns inside the heading matter. *)
Lemma view_trim s hs X (y : row) : assoc Hs s = Some hs ->
  view s X y <-> view s (filter (fun k => mem k hs) X) y.
Proof.
  intros Ehs.
  assert (D : forall z, prel s z -> row_same (drop X z) (drop (filter (fun k => mem k hs) X) z)).
  { intros z Hz k. pose proof (prel_hd s hs z Ehs Hz) as Hh. rewrite !lookup_drop.
    destruct (mem k X) eqn:Ex, (mem k (filter (fun k => mem k hs) X)) eqn:Ef; try reflexivity.
    - symmetry. apply lookup_dom_none. intros Hd. apply (proj1 (Hh k)) in Hd.
      assert (Fm : In k (filter (fun k => mem k hs) X)) by (apply filter_In; split; apply mem_In; assumption).
      apply mem_In in Fm. congruence.
    - apply mem_In, filter_In in Ef as [Ef _]. apply mem_In in Ef. congruence. }
  split; intros [z [Hz E]]; exists z; split; auto.
  - exact (rs_trans _ _ _ E (D z Hz)).
  - exact (rs_trans _ _ _ E (rs_sym _ _ (D z Hz))).
Qed.

Definition trim (r : string) (X : list string) : list string :=
  match assoc Hs r with Some hs => filter (fun k => mem k hs) X | None => X end.

Lemma sup_eq_trim (l : list row) r X : sup_eq l (view r X) -> sup_eq l (view r (trim r X)).
Proof.
  unfold trim. destruct (assoc Hs r) as [hs|] eqn:Ehs; [|exact (fun S => S)].
  apply sup_eq_iff. intros y. apply view_trim. exact Ehs.
Qed.

Lemma same_set_mem X X' k : same_set X X' = true -> mem k X = mem k X'.
Proof.
  unfold same_set. intros E. apply andb_true_iff in E as [E1 E2]. rewrite forallb_forall in E1, E2.
  destruct (mem k X) eqn:M, (mem k X') eqn:M'; auto.
  - apply mem_In in M. rewrite (E1 k M) in M'. discriminate.
  - apply mem_In in M'. rewrite (E2 k M') in M. discriminate.
Qed.

Lemma view_same_set s X X' (y : row) : same_set X X' = true -> view s X y <-> view s X' y.
Proof.
  intros E. assert (D : forall z : row, row_same (drop X z) (drop X' z))
    by (intros z k; rewrite !lookup_drop, (same_set_mem X X' k E); reflexivity).
  split; intros [z [Hz Ez]]; exists z; split; auto.
  - exact (rs_trans _ _ _ Ez (D z)).
  - exact (rs_trans _ _ _ Ez (rs_sym _ _ (D z))).
Qed.

(** What a single-input operator reads or writes: the columns of a
    selection's equalities and constraints, the conservative free variables
    of a Rust payload ([rust_fv], free-variable preservation), a bind's
    target; a semi step compares every column its row shares with the
    provider's result, an anti step its columns.  [avoids X op]: none of
    them is dead. *)
Definition avoids (X : list string) (op : RA.operator V Rust) : bool :=
  match op with
  | RA.Select _ eqs cs =>
      forallb (fun e => negb (mem (eq_left e) X) &&
                        match eq_right e with EVar y => negb (mem y X) | ELit _ => true end) eqs &&
      forallb (fun c => disjoint (Validate.cons_vars c) X) cs
  | RA.Guard _ e _ => disjoint (rust_fv H e) X
  | RA.Bind _ _ z e _ => negb (mem z X) && disjoint (rust_fv H e) X
  | RA.Project _ _ => true
  | RA.Semijoin _ b => match assoc Hs b with Some hb => disjoint X hb | None => false end
  | RA.Anti cols _ _ => disjoint cols X
  | _ => false
  end.

Lemma term_value_agree (x x' : row) t :
  (forall k, In k (Validate.term_vars t) -> lookup x k = lookup x' k) -> term_value H h x t = term_value H h x' t.
Proof. intros A. destruct t as [k| |]; simpl; auto. apply A. left. reflexivity. Qed.

Lemma constraint_den_agree c : forall (x x' : row),
  (forall k, In k (Validate.cons_vars c) -> lookup x k = lookup x' k) -> constraint_den H h x c -> constraint_den H h x' c.
Proof.
  induction c as [a op b|t lo hi|t lits|bs IH] using constraint_ind'; intros x x' A; cbn [Validate.cons_vars constraint_den] in *.
  - assert (E1 : term_value H h x a = term_value H h x' a) by (apply term_value_agree; intros k Hk; apply A; apply in_or_app; left; exact Hk).
    assert (E2 : term_value H h x b = term_value H h x' b) by (apply term_value_agree; intros k Hk; apply A; apply in_or_app; right; exact Hk).
    rewrite E1, E2. tauto.
  - assert (E1 : term_value H h x t = term_value H h x' t) by (apply term_value_agree; intros k Hk; apply A; rewrite !in_app_iff; auto).
    assert (E2 : term_value H h x lo = term_value H h x' lo) by (apply term_value_agree; intros k Hk; apply A; rewrite !in_app_iff; auto).
    assert (E3 : term_value H h x hi = term_value H h x' hi) by (apply term_value_agree; intros k Hk; apply A; rewrite !in_app_iff; auto).
    rewrite E1, E2, E3. tauto.
  - assert (E1 : term_value H h x t = term_value H h x' t) by (apply term_value_agree; exact A).
    rewrite E1. tauto.
  - rewrite !any_P_iff. intros [cs [Hcs Acs]]. exists cs. split; [exact Hcs|]. rewrite all_P_iff in *. intros c Hc.
    rewrite Forall_forall in IH. specialize (IH cs Hcs). rewrite Forall_forall in IH.
    apply (IH c Hc x x'); [|exact (Acs c Hc)].
    intros k Hk. apply A. apply in_flat_map. exists cs. split; [exact Hcs|]. apply in_flat_map. exists c. auto.
Qed.

Lemma equality_den_agree (x x' : row) e :
  lookup x (eq_left e) = lookup x' (eq_left e) ->
  match eq_right e with EVar y => lookup x y = lookup x' y | ELit _ => True end ->
  equality_den x e -> equality_den x' e.
Proof.
  intros E1 E2 [a [Ea Eb]]. exists a. rewrite <- E1. split; [exact Ea|].
  destruct (eq_right e) as [y|v]; simpl in *; [rewrite <- E2|]; exact Eb.
Qed.

Lemma env_agree (x x' : row) e : (forall k, In k (rust_fv H e) -> lookup x k = lookup x' k) ->
  rust_value H e (env h x) = rust_value H e (env h x') /\ rust_test H e (env h x) = rust_test H e (env h x') /\
  rust_iter H e (env h x) = rust_iter H e (env h x').
Proof. intros A. apply Hfvp. intros n Hn. unfold env. rewrite (A n Hn). reflexivity. Qed.

Lemma compat_drop X (z u : row) hb : PhysicalKeys.has_heading hb u -> disjoint X hb = true ->
  RA.compatible_den (drop X z) u <-> RA.compatible_den z u.
Proof.
  intros Hh D. unfold RA.compatible_den. split; intros C k v w Hk Ev Ew.
  - destruct (mem k X) eqn:M.
    + exfalso. assert (Hu : In k (dom u)) by (apply PhysicalKeys.lookup_dom; eauto).
      apply Hh, mem_In in Hu. apply mem_In in M. rewrite (disjoint_spec _ _ k D M) in Hu. discriminate.
    + assert (Ed : lookup (drop X z) k = Some v) by (rewrite lookup_drop, M; exact Ev).
      apply (C k v w); [apply PhysicalKeys.lookup_dom; eauto|exact Ed|exact Ew].
  - rewrite lookup_drop in Ev. destruct (mem k X); [discriminate|].
    apply (C k v w); [apply PhysicalKeys.lookup_dom; eauto|exact Ev|exact Ew].
Qed.

Lemma agree_drop X (z u : row) cols : disjoint cols X = true ->
  RA.agree_den cols (drop X z) u <-> RA.agree_den cols z u.
Proof.
  intros D. unfold RA.agree_den.
  assert (L : forall k, In k cols -> lookup (drop X z) k = lookup z k)
    by (intros k Hk; rewrite lookup_drop, (disjoint_spec _ _ k D Hk); reflexivity).
  split; intros A k Hk; specialize (A k Hk); rewrite (L k Hk) in *; exact A.
Qed.

(** Liveness: an operator that avoids the dead columns commutes with
    dropping them, in both directions. *)
Lemma rowfn_drop op X (z : row) : avoids X op = true ->
  (forall w, rowfn op z w -> exists y, rowfn op (drop X z) y /\ row_same y (drop X w)) /\
  (forall y, rowfn op (drop X z) y -> exists w, rowfn op z w /\ row_same y (drop X w)).
Proof.
  intros Av.
  assert (L : forall k, mem k X = false -> lookup (drop X z) k = lookup z k)
    by (intros k Hk; rewrite lookup_drop, Hk; reflexivity).
  assert (Lfv : forall e, disjoint (rust_fv H e) X = true -> forall k, In k (rust_fv H e) -> lookup (drop X z) k = lookup z k)
    by (intros e D k Hk; apply L; exact (disjoint_spec _ _ k D Hk)).
  destruct op as [| | |s b|s keep|s eqs cs|s e sc|s g y0 e sc| |cols s b|]; cbn [avoids Sequence.rowfn] in Av |- *; try discriminate.
  - (* semi *)
    destruct (assoc Hs b) as [hb|] eqn:Eb; [|discriminate].
    assert (Cm : forall u, prel b u -> RA.compatible_den (drop X z) u <-> RA.compatible_den z u)
      by (intros u Hu; exact (compat_drop X z u hb (prel_hd b hb u Eb Hu) Av)).
    split.
    + intros w [-> [u [Hu C]]]. exists (drop X z).
      split; [split; [reflexivity|exists u; split; [exact Hu|exact (proj2 (Cm u Hu) C)]]|apply rs_refl].
    + intros y [-> [u [Hu C]]]. exists z.
      split; [split; [reflexivity|exists u; split; [exact Hu|exact (proj1 (Cm u Hu) C)]]|apply rs_refl].
  - (* project *)
    assert (C : row_same (restrict (drop X z) keep) (drop X (restrict z keep))).
    { intros k. rewrite lookup_restrict, !lookup_drop, lookup_restrict. destruct (mem k keep), (mem k X); reflexivity. }
    split.
    + intros w ->. exists (restrict (drop X z) keep). split; [reflexivity|exact C].
    + intros y ->. exists (restrict z keep). split; [reflexivity|exact C].
  - (* select *)
    apply andb_true_iff in Av as [Ae Ac]. rewrite forallb_forall in Ae, Ac.
    assert (T : forall a b : row, (forall k, mem k X = false -> lookup a k = lookup b k) ->
                all_P (equality_den a) eqs /\ all_P (constraint_den H h a) cs ->
                all_P (equality_den b) eqs /\ all_P (constraint_den H h b) cs).
    { intros a b Ab [Te Tc]. pose proof (proj1 (all_P_iff _ _) Te) as Te'. pose proof (proj1 (all_P_iff _ _) Tc) as Tc'.
      clear Te Tc. rename Te' into Te, Tc' into Tc. split; apply all_P_iff.
      - intros q Hq. specialize (Ae q Hq). apply andb_true_iff in Ae as [A1 A2]. apply negb_true_iff in A1.
        apply (equality_den_agree a b q (Ab _ A1)); [|exact (Te q Hq)].
        destruct (eq_right q); [apply negb_true_iff in A2; exact (Ab _ A2)|exact I].
      - intros q Hq. apply (constraint_den_agree q a b); [|exact (Tc q Hq)].
        intros k Hk. apply Ab. exact (disjoint_spec _ _ k (Ac q Hq) Hk). }
    split.
    + intros w [-> Tw]. exists (drop X z). split; [split; [reflexivity|]|apply rs_refl].
      apply (T z (drop X z)); [intros k Hk; symmetry; exact (L k Hk)|exact Tw].
    + intros y [-> Ty]. exists z. split; [split; [reflexivity|]|apply rs_refl].
      apply (T (drop X z) z); [intros k Hk; exact (L k Hk)|exact Ty].
  - (* guard *)
    destruct (env_agree (drop X z) z e (Lfv e Av)) as [_ [Ft _]].
    split.
    + intros w [-> T]. exists (drop X z). split; [split; [reflexivity|rewrite Ft; exact T]|apply rs_refl].
    + intros y [-> T]. exists z. split; [split; [reflexivity|rewrite <- Ft; exact T]|apply rs_refl].
  - (* bind *)
    apply andb_true_iff in Av as [Az Ae]. apply negb_true_iff in Az.
    destruct (env_agree (drop X z) z e (Lfv e Ae)) as [Fv [_ Fi]].
    assert (U : forall v, row_same (update (drop X z) y0 v) (drop X (update z y0 v))).
    { intros v k. rewrite lookup_update, !lookup_drop, lookup_update.
      destruct (String.eqb k y0) eqn:Ek; [apply String.eqb_eq in Ek; subst k; rewrite Az; reflexivity|reflexivity]. }
    destruct g; split.
    + intros w [vs [v [Ev [Hv ->]]]]. exists (update (drop X z) y0 v). split; [exists vs, v; rewrite Fi; auto|apply U].
    + intros y [vs [v [Ev [Hv ->]]]]. exists (update z y0 v). split; [exists vs, v; rewrite <- Fi; auto|apply U].
    + intros w [v [Ev ->]]. exists (update (drop X z) y0 v). split; [exists v; rewrite Fv; auto|apply U].
    + intros y [v [Ev ->]]. exists (update z y0 v). split; [exists v; rewrite <- Fv; auto|apply U].
  - (* anti *)
    pose proof (fun u => agree_drop X z u cols Av) as Ag.
    split.
    + intros w [-> N]. exists (drop X z).
      split; [split; [reflexivity|intros [u [Hu A]]; apply N; exists u; split; [exact Hu|exact (proj1 (Ag u) A)]]|apply rs_refl].
    + intros y [-> N]. exists z.
      split; [split; [reflexivity|intros [u [Hu A]]; apply N; exists u; split; [exact Hu|exact (proj2 (Ag u) A)]]|apply rs_refl].
Qed.

Lemma rowfn_view op X (x z y : row) : avoids X op = true -> row_same x (drop X z) -> rowfn op x y ->
  exists w, rowfn op z w /\ row_same y (drop X w).
Proof.
  intros Av E R. destruct (rowfn_same op x (drop X z) y E R) as [y' [R' Ey]].
  destruct (proj2 (rowfn_drop op X z Av) y' R') as [w [Rw Ew]]. exists w. split; [exact Rw|exact (rs_trans _ _ _ Ey Ew)].
Qed.

(** A step that a distinct stream maps injectively (BE-Alpha's per-position
    map and filter): select and guard keep their row, a scalar bind adds a
    column its input lacks, a projection keeps every live column of the
    input heading. *)
Definition inj_op (X : list string) (op : RA.operator V Rust) : bool :=
  match op with
  | RA.Select _ _ _ | RA.Guard _ _ _ | RA.Semijoin _ _ | RA.Anti _ _ _ => true
  | RA.Bind s false z _ _ => match assoc Hs s with Some hs => negb (mem z hs) | None => false end
  | RA.Project s keep => match assoc Hs s with Some hs => forallb (fun k => mem k keep || mem k X) hs | None => false end
  | _ => false
  end.

Lemma inj_single X op : inj_op X op = true -> single_valued op = true.
Proof. destruct op as [| | | | | | |s [|] | | |]; simpl; auto; discriminate. Qed.

Lemma rowfn_inj o s X (x x' y y' : row) :
  path_input o = Some s -> inj_op X (Physical.erase_op o) = true -> view s X x -> view s X x' ->
  rowfn (Physical.erase_op o) x y -> rowfn (Physical.erase_op o) x' y' -> row_same y y' -> row_same x x'.
Proof.
  destruct o as [| |c s' eqs cs|s' e sc|s' [|] z e sc|s' keep| | |c K s' b|c K s' b| |]; simpl; intros Ei Inj Hx Hx'; inversion Ei; subst;
    try discriminate; try (intros [-> _] [-> _]; auto; fail).
  - destruct (assoc Hs s) as [hs|] eqn:Ehs; [|discriminate]. apply negb_true_iff in Inj.
    intros [v [_ ->]] [v' [_ ->]] E. apply (same_on_view s hs X x x' Ehs Hx Hx').
    intros k Hk _. specialize (E k). rewrite !lookup_update in E.
    destruct (String.eqb k z) eqn:Ek; [|exact E]. apply String.eqb_eq in Ek. subst.
    apply mem_In in Hk. rewrite Hk in Inj. discriminate.
  - destruct (assoc Hs s) as [hs|] eqn:Ehs; [|discriminate]. rewrite forallb_forall in Inj.
    intros -> -> E. apply (same_on_view s hs X x x' Ehs Hx Hx').
    intros k Hk Nk. specialize (E k). specialize (Inj k Hk). rewrite Nk, orb_false_r in Inj.
    rewrite !lookup_restrict, Inj in E. exact E.
Qed.

(** *** Row paths *)

Fixpoint chain (prev : string) (pth : list string) : Prop :=
  match pth with
  | [] => True
  | r :: rest => (exists o, pop r = Some o /\ path_input o = Some prev) /\ chain r rest
  end.

Lemma chain_app prev p q : chain prev (p ++ q)%list <-> chain prev p /\ chain (last p prev) q.
Proof.
  revert prev. induction p as [|a p IH]; intros prev; [simpl; tauto|].
  change ((a :: p) ++ q)%list with (a :: (p ++ q))%list. cbn [chain]. rewrite IH, last_cons. tauto.
Qed.

Lemma path_to_chain f s0 r pth : path_to P f s0 r = Some pth -> chain s0 pth /\ last pth s0 = r.
Proof.
  revert r pth. induction f as [|f IH]; intros r pth; simpl;
    destruct (String.eqb r s0) eqn:E; intros Ep; try discriminate;
    try (inversion Ep; subst; apply String.eqb_eq in E; subst; simpl; auto; fail).
  apply bind_some in Ep as [o [Eo Ep]]. apply bind_some in Ep as [s [Es Ep]].
  apply bind_some in Ep as [p [Ep Eq]]. inversion Eq; subst.
  destruct (IH s p Ep) as [C L]. split; [|apply last_last].
  apply chain_app. split; auto. simpl. rewrite L. split; auto. exists o. auto.
Qed.

Fixpoint path_rel (ops : list (RA.operator V Rust)) (x z : row) : Prop :=
  match ops with
  | [] => z = x
  | op :: ops' => exists y, rowfn op x y /\ path_rel ops' y z
  end.

Definition ops_of (pth : list string) (ops : list (RA.operator V Rust)) : Prop :=
  Forall2 (fun n op => option_map Physical.erase_op (pop n) = Some op) pth ops.

Lemma ops_of_cons r o op : option_map Physical.erase_op (pop r) = Some op -> pop r = Some o -> op = Physical.erase_op o.
Proof. intros E1 E2. rewrite E2 in E1. inversion E1. reflexivity. Qed.

Lemma path_den pth : forall prev ops, chain prev pth -> ops_of pth ops ->
  forall z, prel (last pth prev) z <-> exists x, prel prev x /\ path_rel ops x z.
Proof.
  induction pth as [|r rest IH]; intros prev ops C O z; inversion O as [|? op ? ops' Eop O']; subst.
  - cbn [last path_rel]. split; [intros Hz; exists z; auto|intros [x [Hx ->]]; exact Hx].
  - destruct C as [[o [Eo Ei]] C']. pose proof (ops_of_cons r o op Eop Eo) as ->.
    rewrite last_cons, (IH r ops' C' O' z). cbn [path_rel]. split.
    + intros [y [Hy Py]]. apply (prel_op r o y Eo), (rowfn_den o prev y Ei) in Hy as [x [Hx Rx]].
      exists x. split; auto. exists y. auto.
    + intros [x [Hx [y [Rx Py]]]]. exists y. split; auto. apply (prel_op r o y Eo), (rowfn_den o prev y Ei). eauto.
Qed.

Lemma path_run_in ops : forall x s, path_run H db P h ops x s -> forall z, In z s <-> path_rel ops x z.
Proof.
  induction ops as [|op ops' IH]; simpl; intros x s R z.
  - subst. simpl. split; [intros [<-|[]]; reflexivity|intros ->; auto].
  - destruct R as [s1 [ss [[S1 _] [Fr ->]]]]. rewrite in_concat. split.
    + intros [t [Ht Hz]]. destruct (Forall2_in_r _ _ _ t Fr Ht) as [y [Hy Ry]].
      exists y. split; [apply S1; exact Hy|]. apply (IH y t Ry). exact Hz.
    + intros [y [Ry Py]]. destruct (Forall2_in_l _ _ _ y Fr (proj2 (S1 y) Ry)) as [t [Ht Rt]].
      exists t. split; auto. apply (IH y t Rt). exact Py.
Qed.

Lemma path_rel_same ops : forall x x' z, row_same x x' -> path_rel ops x z -> exists z', path_rel ops x' z' /\ row_same z z'.
Proof.
  induction ops as [|op ops' IH]; simpl; intros x x' z E R.
  - subst. exists x'. auto.
  - destruct R as [y [Ry Py]]. destruct (rowfn_same op x x' y E Ry) as [y' [Ry' Ey]].
    destruct (IH y y' z Ey Py) as [z' [Pz' Ez]]. exists z'. split; auto. exists y'. auto.
Qed.

Lemma path_run_short ops : forall x s, forallb single_valued ops = true -> path_run H db P h ops x s -> List.length s <= 1.
Proof.
  induction ops as [|op ops' IH]; simpl; intros x s Sv R; [subst; simpl; lia|].
  apply andb_true_iff in Sv as [S0 Sv]. destruct R as [s1 [ss [[_ L1] [Fr ->]]]].
  specialize (L1 S0). destruct Fr as [|y t s1' ss' Ry F']; simpl; [lia|].
  destruct F' as [|]; simpl in *; [|lia]. rewrite app_nil_r. exact (IH y t Sv Ry).
Qed.

Lemma path_view ops X : forall (x z y : row), forallb (avoids X) ops = true -> row_same x (drop X z) -> path_rel ops x y ->
  exists w, path_rel ops z w /\ row_same y (drop X w).
Proof.
  induction ops as [|op ops' IH]; simpl; intros x z y Av E R.
  - subst y. exists z. split; [reflexivity|exact E].
  - apply andb_true_iff in Av as [A0 Av]. destruct R as [y1 [R1 P1]].
    destruct (rowfn_view op X x z y1 A0 E R1) as [w1 [Rw1 Ew1]].
    destruct (IH y1 w1 y Av Ew1 P1) as [w [Pw Ew]]. exists w. split; [exists w1; auto|exact Ew].
Qed.

Lemma path_view_fwd ops X : forall (z w : row), forallb (avoids X) ops = true -> path_rel ops z w ->
  exists y, path_rel ops (drop X z) y /\ row_same y (drop X w).
Proof.
  induction ops as [|op ops' IH]; simpl; intros z w Av R.
  - subst w. exists (drop X z). split; [reflexivity|apply rs_refl].
  - apply andb_true_iff in Av as [A0 Av]. destruct R as [w1 [R1 P1]].
    destruct (proj1 (rowfn_drop op X z A0) w1 R1) as [y1 [Ry1 Ey1]].
    destruct (IH w1 w Av P1) as [y2 [P2 E2]].
    destruct (path_rel_same ops' (drop X w1) y1 y2 (rs_sym _ _ Ey1) P2) as [y3 [P3 E3]].
    exists y3. split; [exists y1; auto|exact (rs_trans _ _ _ (rs_sym _ _ E3) E2)].
Qed.

Lemma path_inj pth X : forall prev ops, chain prev pth -> ops_of pth ops -> forallb (inj_op X) ops = true ->
  forallb (avoids X) ops = true ->
  forall x x' z z', view prev X x -> view prev X x' -> path_rel ops x z -> path_rel ops x' z' -> row_same z z' -> row_same x x'.
Proof.
  induction pth as [|r rest IH]; intros prev ops C O Inj Av x x' z z' Hx Hx' Px Px' E;
    inversion O as [|? op ? ops' Eop O']; subst; simpl in *.
  - subst. exact E.
  - destruct C as [[o [Eo Ei]] C']. pose proof (ops_of_cons r o op Eop Eo) as ->.
    apply andb_true_iff in Inj as [I0 Inj]. apply andb_true_iff in Av as [A0 Av].
    destruct Px as [y [Ry Py]], Px' as [y' [Ry' Py']].
    assert (Vy : forall a b, view prev X a -> rowfn (Physical.erase_op o) a b -> view r X b).
    { intros a b [za [Hza Ea]] Rab. destruct (rowfn_view _ X a za b A0 Ea Rab) as [w [Rw Ew]].
      exists w. split; [|exact Ew]. apply (prel_op r o w Eo), (rowfn_den o prev w Ei). eauto. }
    exact (rowfn_inj o prev X x x' y y' Ei I0 Hx Hx' Ry Ry'
             (IH r ops' C' O' Inj Av y y' z z' (Vy x y Hx Ry) (Vy x' y' Hx' Ry') Py Py' E)).
Qed.

(** A row path over a stream without the columns [X], none of which the
    path reads: the stream of the path's result without [X]. *)
Lemma map_sound s0 r ops X l0 l :
  path_ops P s0 r = Some ops -> forallb (avoids X) ops = true -> sup_eq l0 (view s0 X) -> map_run H db P h ops l0 l ->
  sup_eq l (view r X) /\ (distinct l0 -> forallb (inj_op X) ops = true -> distinct l).
Proof.
  unfold path_ops. intros Ep Av S0 [ss [Fr ->]].
  apply bind_some in Ep as [pth [Ept Eops]].
  destruct (path_to_chain _ _ _ _ Ept) as [C L].
  assert (O : ops_of pth ops) by (apply mapM_Forall2 in Eops; exact Eops).
  pose proof (path_den pth s0 ops C O) as PD. rewrite L in PD.
  destruct S0 as [A0 B0]. split; [split|].
  - intros y Hy. apply in_concat in Hy as [t [Ht Hy]]. destruct (Forall2_in_r _ _ _ t Fr Ht) as [x [Hx Rx]].
    destruct (A0 x Hx) as [z0 [Hz0 Ez0]].
    destruct (path_view ops X x z0 y Av Ez0 (proj1 (path_run_in ops x t Rx y) Hy)) as [w [Pw Ew]].
    exists w. split; [apply PD; exists z0; auto|exact Ew].
  - intros y [w [Hw Ew]]. apply PD in Hw as [z0 [Hz0 Pz]].
    destruct (path_view_fwd ops X z0 w Av Pz) as [y1 [P1 E1]].
    destruct (B0 (drop X z0) (view_of s0 X z0 Hz0)) as [x' [Hx' Ex']].
    destruct (path_rel_same ops (drop X z0) x' y1 Ex' P1) as [y2 [P2 E2]].
    destruct (Forall2_in_l _ _ _ x' Fr Hx') as [t [Ht Rt]].
    exists y2. split; [apply in_concat; exists t; split; [exact Ht|apply (path_run_in ops x' t Rt); exact P2]|].
    exact (rs_trans _ _ _ Ew (rs_trans _ _ _ (rs_sym _ _ E1) E2)).
  - intros D Inj. apply (distinct_concat l0 ss (path_run H db P h ops) Fr D).
    + intros x t _ Rt. apply distinct_short. apply (path_run_short ops x t); [|exact Rt].
      rewrite forallb_forall in *. intros op Hop. apply (inj_single X). auto.
    + intros x x' t t' u u' Hx Hx' Rt Rt' Hu Hu' E.
      exact (path_inj pth X s0 ops C O Inj Av x x' u u' (A0 x Hx) (A0 x' Hx')
               (proj1 (path_run_in ops x t Rt u) Hu) (proj1 (path_run_in ops x' t' Rt' u') Hu') E).
Qed.

(** *** Rows of a result, and a host rename's scan *)

Fixpoint nodupb (l : list string) : bool :=
  match l with [] => true | x :: l' => negb (mem x l') && nodupb l' end.

Lemma nodupb_spec l : nodupb l = true -> NoDup l.
Proof.
  induction l as [|x l IH]; simpl; intros E; [constructor|].
  apply andb_true_iff in E as [N E]. apply negb_true_iff in N. constructor; auto.
  intros Hx. apply mem_In in Hx. congruence.
Qed.

(** A rename that keeps every declared column (or fixes it by a constant)
    under distinct names: distinct stored tuples give distinct rows. *)
Definition full_rename (R : string) (m : list (string * string)) (C : list (string * term V Rust)) : bool :=
  match assoc (Physical.ph_decls P) R with
  | Some cols => nodupb cols && nodupb (map snd m) && forallb (fun c => mem c (map fst m) || mem c (map fst C)) cols
  | None => false
  end.

Definition rows_uniq (r : string) : bool :=
  match pop r with
  | Some (Physical.PRename R m C) => full_rename R m C
  | Some Physical.PUnit => true
  | _ => false
  end.

(** The stored relations are sets of tuples (the IO set contract). *)
Definition db_sets : Prop := forall R ts, assoc db R = Some ts -> NoDup ts.

Lemma distinct_flat_map_nodup {A} (g : A -> list row) (l : list A) :
  NoDup l -> (forall a, List.length (g a) <= 1) ->
  (forall a a' u u', In a l -> In a' l -> In u (g a) -> In u' (g a') -> row_same u u' -> a = a') ->
  distinct (flat_map g l).
Proof.
  induction l as [|a l IH]; simpl; intros ND L X; [constructor|].
  inversion ND as [|? ? Na ND']; subst. apply distinct_app.
  - apply distinct_short. apply L.
  - apply IH; auto. intros b b' u u' Hb Hb' Hu Hu' E. exact (X b b' u u' (or_intror Hb) (or_intror Hb') Hu Hu' E).
  - intros u u' Hu Hu' E. apply in_flat_map in Hu' as [a' [Ha' Hu']].
    pose proof (X a a' u u' (or_introl eq_refl) (or_intror Ha') Hu Hu' E) as ->. contradiction.
Qed.

Lemma rename_row_lookup (idx : list (nat * string)) (t : list V) x i tgt :
  RA.rename_row idx t = Some x -> NoDup (map snd idx) -> In (i, tgt) idx -> lookup x tgt = nth_error t i.
Proof.
  unfold RA.rename_row. revert x. induction idx as [|[j u] idx IH]; simpl; intros x E ND Hin; [destruct Hin|].
  apply bind_some in E as [p [Ep E]]. apply bind_some in Ep as [v [Ev Ep]]. inversion Ep; subst.
  apply bind_some in E as [ps [Eps E]]. inversion E; subst. simpl.
  inversion ND as [|? ? Nu ND']; subst.
  destruct Hin as [Eq|Hin].
  - inversion Eq; subst. rewrite String.eqb_refl. symmetry. exact Ev.
  - destruct (String.eqb tgt u) eqn:Et.
    + apply String.eqb_eq in Et. subst. exfalso. apply Nu. apply (in_map snd idx (i, u)). exact Hin.
    + exact (IH ps Eps ND' Hin).
Qed.

Lemma index_of_nth c cols i : RA.index_of c cols = Some i -> nth_error cols i = Some c.
Proof.
  revert i. induction cols as [|d cols IH]; simpl; intros i E; [discriminate|].
  destruct (String.eqb c d) eqn:Ec; [inversion E; subst; apply String.eqb_eq in Ec; subst; reflexivity|].
  destruct (RA.index_of c cols) as [j|] eqn:Ej; simpl in E; inversion E; subst. simpl. auto.
Qed.

Lemma index_of_unique cols i c : NoDup cols -> nth_error cols i = Some c -> RA.index_of c cols = Some i.
Proof.
  revert i. induction cols as [|d cols IH]; intros i ND E; [destruct i; discriminate|].
  inversion ND as [|? ? Nd ND']; subst. simpl. destruct i as [|i]; simpl in E.
  - inversion E; subst. rewrite String.eqb_refl. reflexivity.
  - destruct (String.eqb c d) eqn:Ec.
    + apply String.eqb_eq in Ec. subst. exfalso. apply Nd. apply nth_error_In in E. exact E.
    + rewrite (IH i ND' E). reflexivity.
Qed.

Lemma rename_scan_distinct R m C l :
  db_sets -> db_wf (Physical.ph_decls P) db = true -> full_rename R m C = true ->
  rename_scan H db P h R m C l -> distinct l.
Proof.
  intros Sets Wf Full [cols [ts [[idx cs] [ts' [Ec [Et [Ep [Pm ->]]]]]]]].
  unfold full_rename in Full. rewrite Ec in Full.
  apply andb_true_iff in Full as [Full Cov]. apply andb_true_iff in Full as [Nc Nm].
  apply nodupb_spec in Nc, Nm. rewrite forallb_forall in Cov.
  unfold RA.rename_prep in Ep. apply bind_some in Ep as [idx' [Eidx Ep]].
  apply bind_some in Ep as [cs' [Ecs Ep]]. inversion Ep; subst idx' cs'. cbn [fst snd].
  assert (Nidx : NoDup (map snd idx)) by (rewrite (PhysicalKeys.mapM_pairs_snd (fun c => RA.index_of c cols) _ _ Eidx); exact Nm).
  apply mapM_Forall2 in Eidx. apply mapM_Forall2 in Ecs.
  assert (Wt : forall t, In t ts' -> List.length t = List.length cols).
  { intros t Ht. apply (Permutation_in _ Pm) in Ht. unfold db_wf in Wf. rewrite forallb_forall in Wf.
    assert (Hd : In (R, cols) (Physical.ph_decls P)).
    { clear -Ec. induction (Physical.ph_decls P) as [|[k v] ds IH]; simpl in *; [discriminate|].
      destruct (String.eqb R k) eqn:E; [inversion Ec; subst; apply String.eqb_eq in E; subst; auto|auto]. }
    specialize (Wf _ Hd). simpl in Wf. rewrite Et in Wf. rewrite forallb_forall in Wf.
    apply Nat.eqb_eq. exact (Wf t Ht). }
  apply distinct_flat_map_nodup.
  - apply (Permutation_NoDup (Permutation_sym Pm)). exact (Sets R ts Et).
  - intros t. destruct (RA.constants_hold H cs t); [destruct (RA.rename_row idx t); simpl; lia|simpl; lia].
  - intros t t' u u' Ht Ht' Hu Hu' E.
    destruct (RA.constants_hold H cs t) eqn:Ct; [|destruct Hu].
    destruct (RA.rename_row idx t) as [x|] eqn:Rt; [|destruct Hu]. destruct Hu as [<-|[]].
    destruct (RA.constants_hold H cs t') eqn:Ct'; [|destruct Hu'].
    destruct (RA.rename_row idx t') as [x'|] eqn:Rt'; [|destruct Hu']. destruct Hu' as [<-|[]].
    apply (RA.constants_hold_spec H) in Ct, Ct'.
    apply nth_error_ext. intros i.
    destruct (lt_dec i (List.length cols)) as [Li|Li].
    + destruct (nth_error cols i) as [c|] eqn:Eci; [|apply nth_error_None in Eci; lia].
      pose proof (index_of_unique cols i c Nc Eci) as Ei.
      specialize (Cov c (nth_error_In _ _ Eci)). apply orb_true_iff in Cov as [Cm|Cc]; apply mem_In in Cm || apply mem_In in Cc.
      * apply in_map_iff in Cm as [[c' tgt] [Ec' Hm]]. simpl in Ec'. subst c'.
        destruct (Forall2_in_l _ _ _ _ Eidx Hm) as [[j tgt'] [Hj Ej]]. simpl in Ej.
        rewrite Ei in Ej. simpl in Ej. injection Ej as Eij Etg. subst j tgt'.
        rewrite <- (rename_row_lookup idx t x i tgt Rt Nidx Hj), <- (rename_row_lookup idx t' x' i tgt Rt' Nidx Hj).
        apply E.
      * apply in_map_iff in Cc as [[c' te] [Ec' Hm]]. simpl in Ec'. subst c'.
        destruct (Forall2_in_l _ _ _ _ Ecs Hm) as [[j v] [Hj Ej]]. simpl in Ej.
        rewrite Ei in Ej. simpl in Ej. destruct (term_value H h [] te) as [w|]; simpl in Ej; [|discriminate].
        injection Ej as Eij Ew. subst j w.
        pose proof (Ct _ Hj) as C1. pose proof (Ct' _ Hj) as C2. simpl in C1, C2. congruence.
    + assert (Lt : List.length t <= i) by (rewrite (Wt t Ht); lia).
      assert (Lt' : List.length t' <= i) by (rewrite (Wt t' Ht'); lia).
      apply nth_error_None in Lt, Lt'. congruence.
Qed.

Lemma rows_sound r l :
  db_sets -> db_wf (Physical.ph_decls P) db = true -> rows_run H db P h r l ->
  sup_eq l (prel r) /\ (rows_uniq r = true -> distinct l).
Proof.
  intros Sets Wf [S [Ren Un]]. split; [exact S|]. unfold rows_uniq.
  destruct (pop r) as [o|] eqn:Eo; [|discriminate]. destruct o; try discriminate.
  - intros _. apply distinct_short. apply Un. reflexivity.
  - intros Full. exact (rename_scan_distinct _ _ _ l Sets Wf Full (Ren _ _ _ eq_refl)).
Qed.

(** *** Membership and probes *)

Lemma agree_same_set K K' (x y : row) : same_set K K' = true -> RA.agree_den K x y <-> RA.agree_den K' x y.
Proof.
  unfold same_set. intros E. apply andb_true_iff in E as [E1 E2]. rewrite forallb_forall in E1, E2.
  unfold RA.agree_den. split; intros A k Hk; apply A; apply mem_In; [apply E2|apply E1]; exact Hk.
Qed.

Definition keyed_read (l b : string) (K : list string) (l' b' : string) (K' : list string) : bool :=
  String.eqb l l' && String.eqb b b' && same_set K K'.

(** The Physical membership read a [compact r (lookup b [K] l)] stands
    for, and the columns its stream lacks: none for a semi or anti join; for
    a probe, the provider's columns outside [K] (the probe's rows carry them,
    the membership filter keeps only the rows of [l]). *)
Definition membership_dead (o : Physical.operator V Rust) (b : string) (K : list string) (l : string)
    : option (list string) :=
  match o with
  | Physical.PSemi _ K' l' b' =>
      if keyed_read l b K l' b' K' then if PhysicalKeys.key_is_common Hs K l b then Some [] else None else None
  | Physical.PProbe _ K' l' b' =>
      if keyed_read l b K l' b' K' then
        if PhysicalKeys.key_is_common Hs K l b then option_map (filter (fun k => negb (mem k K))) (assoc Hs b) else None
      else None
  | Physical.PAnti _ cols l' b' => if keyed_read l b K l' b' cols then Some [] else None
  | _ => None
  end.

Lemma keyed_read_spec l b K l' b' K' : keyed_read l b K l' b' K' = true -> l' = l /\ b' = b /\ same_set K K' = true.
Proof.
  unfold keyed_read. intros E. apply andb_true_iff in E as [E S]. apply andb_true_iff in E as [El Eb].
  apply String.eqb_eq in El, Eb. auto.
Qed.

(** A probe's row without the provider's non-key columns is its left row. *)
Lemma probe_drop hl hb K Xl (z0 w : row) :
  PhysicalKeys.has_heading hl z0 -> PhysicalKeys.has_heading hb w ->
  (forall k, In k K -> In k hl /\ In k hb) -> (forall k, In k hl -> In k hb -> In k K) ->
  row_same (drop Xl z0) (drop (Xl ++ filter (fun k => negb (mem k K)) hb) (merge z0 w)).
Proof.
  intros Hz Hw K1 K2 k. rewrite !lookup_drop, mem_app_or, lookup_merge.
  destruct (mem k Xl) eqn:Mx; [reflexivity|]. cbn [orb].
  destruct (mem k (filter (fun k => negb (mem k K)) hb)) eqn:Md.
  - apply mem_In, filter_In in Md as [Hb Nk]. apply negb_true_iff, mem_false in Nk.
    apply lookup_dom_none. intros Hd. apply Nk. apply K2; [apply Hz; exact Hd|exact Hb].
  - destruct (lookup z0 k) as [v|] eqn:Ez; [reflexivity|].
    symmetry. apply lookup_dom_none. intros Hd. apply Hw in Hd.
    assert (Kk : In k K).
    { destruct (in_dec string_dec k K) as [Kk|Kk]; [exact Kk|].
      assert (Fm : In k (filter (fun k => negb (mem k K)) hb))
        by (apply filter_In; split; [exact Hd|apply negb_true_iff, mem_false; exact Kk]).
      apply mem_In in Fm. congruence. }
    destruct (proj1 (PhysicalKeys.lookup_dom z0 k) (proj2 (Hz k) (proj1 (K1 k Kk)))) as [v Ev]. congruence.
Qed.

Lemma memb_char r o b K l Xl Dx :
  pop r = Some o -> membership_dead o b K l = Some Dx ->
  match o with Physical.PSemi _ _ _ _ | Physical.PProbe _ _ _ _ => True | _ => False end ->
  (forall z0 w, prel l z0 -> prel b w -> RA.agree_den K z0 w -> view r (Xl ++ Dx) (drop Xl z0)) /\
  (forall y, view r (Xl ++ Dx) y -> exists z0, prel l z0 /\ row_same y (drop Xl z0) /\
                                           exists w, prel b w /\ RA.agree_den K z0 w).
Proof.
  intros Eo Ok Kind.
  destruct o as [| | | | | |c K' l' b'| |c K' l' b'| | |]; try contradiction; cbn [membership_dead] in Ok;
    destruct (keyed_read l b K l' b' K') eqn:Kr; try discriminate;
    destruct (PhysicalKeys.key_is_common Hs K l b) eqn:Kc; try discriminate;
    destruct (keyed_read_spec _ _ _ _ _ _ Kr) as [-> [-> _]];
    destruct (PhysicalKeys.key_is_common_spec _ _ _ _ Kc) as [hl [hb [El [Eb [K1 K2]]]]];
    assert (AC : forall x y, prel l x -> prel b y -> RA.agree_den K x y <-> RA.compatible_den x y)
      by (intros x y Hx Hy; apply (PhysicalKeys.agree_compatible hl hb K x y); auto;
          [exact (prel_hd l hl x El Hx)|exact (prel_hd b hb y Eb Hy)]).
  - (* probe *)
    rewrite Eb in Ok. simpl in Ok. inversion Ok; subst Dx. split.
    + intros z0 w Hz Hw A. exists (merge z0 w). split.
      * apply (prel_op r _ _ Eo). cbn [Physical.erase_op RA.den_op]. fold (prel l) (prel b).
        exists z0, w. split; [exact Hz|]. split; [exact Hw|]. split; [apply AC; auto|reflexivity].
      * exact (probe_drop hl hb K Xl z0 w (prel_hd l hl z0 El Hz) (prel_hd b hb w Eb Hw) K1 K2).
    + intros y [z [Hz E]]. apply (prel_op r _ _ Eo) in Hz. cbn [Physical.erase_op RA.den_op] in Hz. fold (prel l) (prel b) in Hz.
      destruct Hz as [z0 [w [Hz0 [Hw [Cm ->]]]]]. exists z0. split; [exact Hz0|]. split.
      * exact (rs_trans _ _ _ E (rs_sym _ _ (probe_drop hl hb K Xl z0 w (prel_hd l hl z0 El Hz0) (prel_hd b hb w Eb Hw) K1 K2))).
      * exists w. split; [exact Hw|apply AC; auto].
  - (* semi *)
    simpl in Ok. inversion Ok; subst Dx. rewrite app_nil_r. split.
    + intros z0 w Hz Hw A. exists z0. split; [|apply rs_refl].
      apply (prel_op r _ _ Eo). cbn [Physical.erase_op RA.den_op]. fold (prel l) (prel b).
      split; [exact Hz|]. exists w. split; [exact Hw|apply AC; auto].
    + intros y [z [Hz E]]. apply (prel_op r _ _ Eo) in Hz. cbn [Physical.erase_op RA.den_op] in Hz. fold (prel l) (prel b) in Hz.
      destruct Hz as [Hz [w [Hw Cm]]]. exists z. split; [exact Hz|]. split; [exact E|].
      exists w. split; [exact Hw|apply AC; auto].
Qed.

Lemma anti_char r c cols l' b' b K l Dx :
  pop r = Some (Physical.PAnti c cols l' b') -> membership_dead (Physical.PAnti c cols l' b') b K l = Some Dx ->
  Dx = [] /\ forall z, prel r z <-> prel l z /\ ~ exists y, prel b y /\ RA.agree_den K z y.
Proof.
  intros Eo Ok. cbn [membership_dead] in Ok. destruct (keyed_read l b K l' b' cols) eqn:Kr; [|discriminate].
  simpl in Ok. inversion Ok; subst Dx. destruct (keyed_read_spec _ _ _ _ _ _ Kr) as [-> [-> Ks]]. split; [reflexivity|].
  intros z. rewrite (prel_op r _ z Eo). cbn [Physical.erase_op RA.den_op]. fold (prel l) (prel b).
  split; intros [Hz N]; split; auto; intros [y [Hy A]]; apply N; exists y; split; auto;
    [apply (agree_same_set K cols)|apply (agree_same_set K cols)]; auto.
Qed.

Lemma agreeb_iff K (x y : row) : agreeb H K x y = true <-> RA.agree_den K x y.
Proof. apply RA.agree_spec. Qed.

(** The membership test of a stream row against a provider stream, both
    without some columns, none of them a key column. *)
Lemma exists_agree_view K Xl Xb (x z0 : row) lb b :
  sup_eq lb (view b Xb) -> disjoint K Xl = true -> disjoint K Xb = true -> row_same x (drop Xl z0) ->
  (existsb (agreeb H K x) lb = true <-> exists w, prel b w /\ RA.agree_den K z0 w).
Proof.
  intros [A B] Dl Db Ex. rewrite existsb_exists.
  assert (Lx : forall k, In k K -> lookup x k = lookup z0 k)
    by (intros k Hk; exact (view_lookup Xl x z0 Ex k (disjoint_spec _ _ k Dl Hk))).
  split.
  - intros [y [Hy Ag]]. apply agreeb_iff in Ag. destruct (A y Hy) as [w [Hw Ew]]. exists w. split; [exact Hw|].
    intros k Hk. rewrite <- (Lx k Hk), (Ag k Hk). exact (view_lookup Xb y w Ew k (disjoint_spec _ _ k Db Hk)).
  - intros [w [Hw Ag]]. destruct (B (drop Xb w) (view_of b Xb w Hw)) as [y [Hy Ey]]. exists y. split; [exact Hy|].
    apply agreeb_iff. intros k Hk. rewrite (Lx k Hk), (Ag k Hk), <- Ey, lookup_drop, (disjoint_spec _ _ k Db Hk).
    reflexivity.
Qed.

(** [compact r (lookup b [K] l)]: the rows of [l]'s stream that have (semi,
    probe) or lack (anti) a partner in [b]'s; for a probe, the stream of
    [r] without the provider's non-key columns. *)
Lemma membership_sound r o b K l Xl Xb Dx l0 lb lout :
  pop r = Some o -> membership_dead o b K l = Some Dx -> disjoint K Xl = true -> disjoint K Xb = true ->
  sup_eq l0 (view l Xl) -> sup_eq lb (view b Xb) ->
  match o with
  | Physical.PSemi _ _ _ _ | Physical.PProbe _ _ _ _ => lout = filter (fun x => existsb (agreeb H K x) lb) l0
  | Physical.PAnti _ _ _ _ => lout = filter (fun x => negb (existsb (agreeb H K x) lb)) l0
  | _ => False
  end ->
  sup_eq lout (view r (Xl ++ Dx)) /\ (distinct l0 -> distinct lout).
Proof.
  intros Eo Ok Dl Db S0 Sb Elo. destruct S0 as [A0 B0].
  assert (Pos : match o with Physical.PSemi _ _ _ _ | Physical.PProbe _ _ _ _ => True | _ => False end ->
                lout = filter (fun x => existsb (agreeb H K x) lb) l0 -> sup_eq lout (view r (Xl ++ Dx))).
  { intros Kind ->. destruct (memb_char r o b K l Xl Dx Eo Ok Kind) as [C1 C2]. split.
    - intros x Hx. apply filter_In in Hx as [Hx E]. destruct (A0 x Hx) as [z0 [Hz0 Ez0]].
      destruct (proj1 (exists_agree_view K Xl Xb x z0 lb b Sb Dl Db Ez0) E) as [w [Hw Ag]].
      exact (view_same r _ _ _ (rs_sym _ _ Ez0) (C1 z0 w Hz0 Hw Ag)).
    - intros y Vy. destruct (C2 y Vy) as [z0 [Hz0 [Ey [w [Hw Ag]]]]].
      destruct (B0 (drop Xl z0) (view_of l Xl z0 Hz0)) as [x [Hx Ex]]. exists x. split; [|exact (rs_trans _ _ _ Ey Ex)].
      apply filter_In. split; [exact Hx|]. apply (exists_agree_view K Xl Xb x z0 lb b Sb Dl Db (rs_sym _ _ Ex)). eauto. }
  destruct o as [| | | | | |c K' l' b'|c K' l' b'|c K' l' b'|c K' l' b'| |]; try contradiction;
    (split; [|intros D; subst lout; apply distinct_filter; exact D]); try (apply Pos; [exact I|exact Elo]).
  destruct (anti_char r c K' l' b' b K l Dx Eo Ok) as [-> AC]. rewrite app_nil_r. subst lout. split.
  - intros x Hx. apply filter_In in Hx as [Hx E]. apply negb_true_iff in E. destruct (A0 x Hx) as [z0 [Hz0 Ez0]].
    exists z0. split; [|exact Ez0]. apply AC. split; [exact Hz0|]. intros Ex.
    rewrite (proj2 (exists_agree_view K Xl Xb x z0 lb b Sb Dl Db Ez0) Ex) in E. discriminate.
  - intros y [z [Hz E]]. apply AC in Hz as [Hz N].
    destruct (B0 (drop Xl z) (view_of l Xl z Hz)) as [x [Hx Ex]]. exists x. split; [|exact (rs_trans _ _ _ E Ex)].
    apply filter_In. split; [exact Hx|]. apply negb_true_iff. destruct (existsb (agreeb H K x) lb) eqn:Ee; [|reflexivity].
    exfalso. exact (N (proj1 (exists_agree_view K Xl Xb x z lb b Sb Dl Db (rs_sym _ _ Ex)) Ee)).
Qed.

(** The columns each side of a [flatten] has dropped are not columns of the
    other side. *)
Definition apart (Xl Xb : list string) (l b : string) : bool :=
  match assoc Hs l, assoc Hs b with
  | Some hl, Some hb => disjoint Xl hb && disjoint Xb hl
  | _, _ => false
  end.

Lemma merge_drop Xl Xb (z0 w : row) :
  (forall k, In k Xl -> lookup w k = None) -> (forall k, In k Xb -> lookup z0 k = None) ->
  row_same (merge (drop Xl z0) (drop Xb w)) (drop (Xl ++ Xb) (merge z0 w)).
Proof.
  intros Nw Nz k. rewrite lookup_merge, !lookup_drop, mem_app_or, lookup_merge.
  destruct (mem k Xl) eqn:Ml; destruct (mem k Xb) eqn:Mb; simpl; try reflexivity.
  - apply Nw. apply mem_In. exact Ml.
  - rewrite (Nz k (proj1 (mem_In k Xb) Mb)). reflexivity.
Qed.

(** BE-Bind: [flatten (lookup b [K] t)] is the probe or merge it reads,
    without the columns either stream has dropped. *)
Lemma flatten_sound j b K l Xl Xb l0 lb lout :
  find_join P b K l = Some j -> PhysicalKeys.key_is_common Hs K l b = true -> apart Xl Xb l b = true ->
  sup_eq l0 (view l Xl) -> sup_eq lb (view b Xb) ->
  lout = flat_map (fun x => map (merge x) (filter (agreeb H K x) lb)) l0 ->
  sup_eq lout (view j (Xl ++ Xb)) /\ (distinct l0 -> distinct lb -> distinct lout).
Proof.
  intros Ej Kc Ap [A0 B0] [Ab Bb] ->.
  destruct (PhysicalKeys.key_is_common_spec _ _ _ _ Kc) as [hl [hb [El [Eb [K1 K2]]]]].
  unfold apart in Ap. rewrite El, Eb in Ap. apply andb_true_iff in Ap as [Dl Db].
  unfold find_join in Ej. destruct (find _ (Physical.ph_defs P)) as [d|] eqn:Ef; [|discriminate].
  simpl in Ej. inversion Ej; subst j. apply find_some in Ef as [Hd Ed].
  assert (Char : forall z, prel (Physical.d_name d) z <->
                   exists x y, prel l x /\ prel b y /\ RA.compatible_den x y /\ z = merge x y).
  { intros z. rewrite (prel_fix _ d z (pdef_of d Hd)).
    destruct (Physical.d_op d) as [| | | | | |c K' l' b'|c K' l' b'| | | |]; try discriminate; simpl in Ed |- *;
      apply andb_true_iff in Ed as [Ed _]; apply andb_true_iff in Ed as [El' Eb'];
      apply String.eqb_eq in El', Eb'; subst l' b'; reflexivity. }
  assert (Hl := fun x Hx => prel_hd l hl x El Hx). assert (Hb := fun y Hy => prel_hd b hb y Eb Hy).
  assert (AC : forall x y, prel l x -> prel b y -> RA.agree_den K x y <-> RA.compatible_den x y)
    by (intros x y Hx Hy; apply (PhysicalKeys.agree_compatible hl hb K x y); auto).
  assert (Nw : forall w, prel b w -> forall k, In k Xl -> lookup w k = None).
  { intros w Hw k Hk. apply lookup_dom_none. intros Hk2. apply (Hb w Hw), mem_In in Hk2.
    rewrite (disjoint_spec _ _ k Dl Hk) in Hk2. discriminate. }
  assert (Nz : forall z, prel l z -> forall k, In k Xb -> lookup z k = None).
  { intros z Hz k Hk. apply lookup_dom_none. intros Hk2. apply (Hl z Hz), mem_In in Hk2.
    rewrite (disjoint_spec _ _ k Db Hk) in Hk2. discriminate. }
  assert (KX : forall k X hs, In k K -> In k hs -> disjoint X hs = true -> mem k X = false).
  { intros k X hs Hk Hh D. destruct (mem k X) eqn:M; [|reflexivity]. apply mem_In in M.
    pose proof (disjoint_spec _ _ k D M) as Fm. apply mem_In in Hh. congruence. }
  assert (AG : forall x y z0 w, row_same x (drop Xl z0) -> row_same y (drop Xb w) ->
                 RA.agree_den K x y <-> RA.agree_den K z0 w).
  { intros x y z0 w Ex Ey.
    assert (E : forall k, In k K -> lookup x k = lookup z0 k /\ lookup y k = lookup w k).
    { intros k Hk. split.
      - exact (view_lookup Xl x z0 Ex k (KX k Xl hb Hk (proj2 (K1 k Hk)) Dl)).
      - exact (view_lookup Xb y w Ey k (KX k Xb hl Hk (proj1 (K1 k Hk)) Db)). }
    unfold RA.agree_den. split; intros A k Hk; destruct (E k Hk) as [E1 E2]; specialize (A k Hk); congruence. }
  split; [split|].
  - intros u Hu. apply in_flat_map in Hu as [x [Hx Hu]]. apply in_map_iff in Hu as [y [<- Hy]].
    apply filter_In in Hy as [Hy Ag]. apply agreeb_iff in Ag.
    destruct (A0 x Hx) as [z0 [Hz0 Ex]]. destruct (Ab y Hy) as [w [Hw Ey]].
    exists (merge z0 w). split.
    + apply Char. exists z0, w. split; [exact Hz0|]. split; [exact Hw|].
      split; [apply AC; auto; apply (AG x y z0 w Ex Ey); exact Ag|reflexivity].
    + exact (rs_trans _ _ _ (merge_same _ _ _ _ Ex Ey) (merge_drop Xl Xb z0 w (Nw w Hw) (Nz z0 Hz0))).
  - intros u [z [Hz Eu]]. apply Char in Hz as [z0 [w [Hz0 [Hw [C ->]]]]].
    destruct (B0 (drop Xl z0) (view_of l Xl z0 Hz0)) as [x' [Hx' Ex]].
    destruct (Bb (drop Xb w) (view_of b Xb w Hw)) as [y' [Hy' Ey]].
    exists (merge x' y'). split.
    + apply in_flat_map. exists x'. split; [exact Hx'|]. apply in_map. apply filter_In. split; [exact Hy'|].
      apply agreeb_iff. apply (AG x' y' z0 w (rs_sym _ _ Ex) (rs_sym _ _ Ey)). apply AC; auto.
    + exact (rs_trans _ _ _ Eu (rs_trans _ _ _ (rs_sym _ _ (merge_drop Xl Xb z0 w (Nw w Hw) (Nz z0 Hz0)))
                                         (merge_same _ _ _ _ Ex Ey))).
  - intros D0 Db0. rewrite flat_map_concat_map.
    apply (distinct_concat l0 _ (fun x s => s = map (merge x) (filter (agreeb H K x) lb))).
    + clear. induction l0 as [|x l0 IH]; simpl; constructor; auto.
    + exact D0.
    + intros x s Hx ->. apply distinct_map; [apply distinct_filter; exact Db0|].
      intros y y' Hy Hy' E. apply filter_In in Hy as [Hy Ag]. apply filter_In in Hy' as [Hy' Ag'].
      apply agreeb_iff in Ag, Ag'.
      apply (same_on_view b hb Xb y y' Eb (Ab y Hy) (Ab y' Hy')). intros k Hk _. specialize (E k).
      rewrite !lookup_merge in E. destruct (lookup x k) as [v|] eqn:Ek.
      * destruct (view_in_heading l hl Xl x k v El (A0 x Hx) Ek) as [Hkl _].
        assert (Kk : In k K) by (apply K2; [exact Hkl|exact Hk]).
        rewrite <- (Ag k Kk), <- (Ag' k Kk). reflexivity.
      * exact E.
    + intros x x' s s' u u' Hx Hx' -> -> Hu Hu' E.
      apply in_map_iff in Hu as [y [<- Hy]]. apply in_map_iff in Hu' as [y' [<- Hy']].
      apply (same_on_view l hl Xl x x' El (A0 x Hx) (A0 x' Hx')). intros k Hk Mk. specialize (E k).
      rewrite !lookup_merge in E.
      destruct (view_has l hl Xl x k El (A0 x Hx) Hk Mk) as [v Ev].
      destruct (view_has l hl Xl x' k El (A0 x' Hx') Hk Mk) as [v' Ev'].
      rewrite Ev, Ev' in *. exact E.
Qed.

(** *** Group *)

Lemma dedup_same_id (a : list row) : distinct a -> dedup_same H a = a.
Proof.
  unfold distinct. induction 1 as [|x a Fx D IH]; simpl; [reflexivity|].
  destruct (existsb (same_rowb H x) a) eqn:E.
  - apply existsb_exists in E as [y [Hy Ey]]. apply (same_rowb_spec H) in Ey.
    rewrite Forall_forall in Fx. exfalso. exact (Fx y Hy Ey).
  - rewrite IH. reflexivity.
Qed.

Lemma gstream_interp (a : list row) keys aggs : distinct a -> gstream H h a keys aggs = group_interp H h a keys aggs.
Proof. intros D. unfold gstream, group_interp. rewrite (dedup_same_id a D). reflexivity. Qed.

Lemma group_den_sup (a : list row) S keys aggs r :
  sup_eq a S -> group_den H h (fun x => In x a) keys aggs r <-> group_den H h S keys aggs r.
Proof.
  intros [A B]. split.
  - intros [kv [ms [Lk [Pms [Mem [Cov [Ne [avs [Ea ->]]]]]]]]].
    exists kv, ms. split; [exact Lk|]. split; [exact Pms|]. split.
    + intros m Hm. destruct (Mem m Hm) as [Hm' Km]. split; [apply A; exact Hm'|exact Km].
    + split; [|split; [exact Ne|exists avs; auto]].
      intros x Sx Kx. destruct (B x Sx) as [x' [Hx' E]].
      assert (Kx' : mapM (env h x') keys = Some kv) by (rewrite <- Kx; apply mapM_ext_in; intros n _; symmetry; apply env_same; exact E).
      destruct (Cov x' Hx' Kx') as [m [Hm Em]]. exists m. split; auto. exact (rs_trans _ _ _ E Em).
  - intros [kv [ms [Lk [Pms [Mem [Cov [Ne [avs [Ea ->]]]]]]]]].
    destruct (Forall2_choice (fun m' m => In m' a /\ row_same m m') ms) as [ms' F2].
    { intros m Hm. destruct (B m (proj1 (Mem m Hm))) as [m' [Hm' E]]. eauto. }
    assert (Cov1 : forall m, In m ms -> exists m', In m' ms' /\ row_same m m').
    { intros m Hm. destruct (Forall2_in_r _ _ _ m F2 Hm) as [m' [Hm' [_ E]]]. eauto. }
    assert (Cov2 : forall m', In m' ms' -> exists m, In m ms /\ row_same m m').
    { intros m' Hm'. destruct (Forall2_in_l _ _ _ m' F2 Hm') as [m [Hm [_ E]]]. eauto. }
    assert (Pms' : ForallOrdPairs (fun a b => ~ row_same a b) ms').
    { clear -F2 Pms. induction F2 as [|m' m ms' ms [_ E] F IH]; [constructor|].
      inversion Pms as [|? ? Fm Pms0]; subst. constructor; [|auto].
      apply Forall_forall. intros n' Hn' En. destruct (Forall2_in_l _ _ _ n' F Hn') as [n [Hn [_ En']]].
      rewrite Forall_forall in Fm. apply (Fm n Hn). exact (rs_trans _ _ _ E (rs_trans _ _ _ En (rs_sym _ _ En'))). }
    exists kv, ms'. split; [exact Lk|]. split; [exact Pms'|]. split; [|split; [|split]].
    + intros m' Hm'. destruct (Forall2_in_l _ _ _ m' F2 Hm') as [m [Hm [Hin E]]]. split; [exact Hin|].
      rewrite <- (proj2 (Mem m Hm)). apply mapM_ext_in. intros n _. symmetry. apply env_same. exact E.
    + intros x Hx Kx. destruct (Cov x (A x Hx) Kx) as [m [Hm E]]. destruct (Cov1 m Hm) as [m' [Hm' E']].
      exists m'. split; auto. exact (rs_trans _ _ _ E E').
    + destruct Ne as [Ne|Ne]; [left|right; exact Ne]. destruct ms as [|m ms]; [congruence|].
      inversion F2; subst. discriminate.
    + exists avs. split; [|reflexivity]. rewrite <- Ea. apply mapM_ext_in. intros a0 _.
      symmetry. apply (agg_row_equiv H h ms ms' a0 Pms Pms' Cov1 Cov2).
Qed.

(** [group_den] depends on its input only up to [row_same]. *)
Lemma group_den_sim (S1 S2 : row -> Prop) keys aggs r :
  (forall x, S1 x -> exists z, S2 z /\ row_same x z) -> (forall z, S2 z -> exists x, S1 x /\ row_same z x) ->
  group_den H h S2 keys aggs r -> group_den H h S1 keys aggs r.
Proof.
  intros A B [kv [ms [Lk [Pms [Mem [Cov [Ne [avs [Ea ->]]]]]]]]].
  destruct (Forall2_choice (fun m' m => S1 m' /\ row_same m m') ms) as [ms' F2].
  { intros m Hm. destruct (B m (proj1 (Mem m Hm))) as [m' [Hm' E]]. eauto. }
  assert (Cov1 : forall m, In m ms -> exists m', In m' ms' /\ row_same m m').
  { intros m Hm. destruct (Forall2_in_r _ _ _ m F2 Hm) as [m' [Hm' [_ E]]]. eauto. }
  assert (Cov2 : forall m', In m' ms' -> exists m, In m ms /\ row_same m m').
  { intros m' Hm'. destruct (Forall2_in_l _ _ _ m' F2 Hm') as [m [Hm [_ E]]]. eauto. }
  assert (Pms' : ForallOrdPairs (fun a b => ~ row_same a b) ms').
  { clear -F2 Pms. induction F2 as [|m' m ms' ms [_ E] F IH]; [constructor|].
    inversion Pms as [|? ? Fm Pms0]; subst. constructor; [|auto].
    apply Forall_forall. intros n' Hn' En. destruct (Forall2_in_l _ _ _ n' F Hn') as [n [Hn [_ En']]].
    rewrite Forall_forall in Fm. apply (Fm n Hn). exact (rs_trans _ _ _ E (rs_trans _ _ _ En (rs_sym _ _ En'))). }
  exists kv, ms'. split; [exact Lk|]. split; [exact Pms'|]. split; [|split; [|split]].
  - intros m' Hm'. destruct (Forall2_in_l _ _ _ m' F2 Hm') as [m [Hm [Hin E]]]. split; [exact Hin|].
    rewrite <- (proj2 (Mem m Hm)). apply mapM_ext_in. intros n _. symmetry. apply env_same. exact E.
  - intros x Sx Kx. destruct (A x Sx) as [z [Sz Ez]].
    assert (Kz : mapM (env h z) keys = Some kv) by (rewrite <- Kx; apply mapM_ext_in; intros n _; symmetry; apply env_same; exact Ez).
    destruct (Cov z Sz Kz) as [m [Hm Em]]. destruct (Cov1 m Hm) as [m' [Hm' E']].
    exists m'. split; [exact Hm'|]. exact (rs_trans _ _ _ Ez (rs_trans _ _ _ Em E')).
  - destruct Ne as [Ne|Ne]; [left|right; exact Ne]. destruct ms as [|m ms]; [congruence|].
    inversion F2; subst. discriminate.
  - exists avs. split; [|reflexivity]. rewrite <- Ea. apply mapM_ext_in. intros a0 _.
    symmetry. apply (agg_row_equiv H h ms ms' a0 Pms Pms' Cov1 Cov2).
Qed.

(** The group over a stream whose support is [s]'s rows. *)
Lemma group_view (l0 : list row) s keys aggs r :
  sup_eq l0 (view s []) -> group_den H h (fun x => In x l0) keys aggs r <-> group_den H h (prel s) keys aggs r.
Proof.
  intros S. rewrite (group_den_sup l0 (view s []) keys aggs r S).
  split; apply group_den_sim.
  - intros x Hx. exists x. split; [exists x; split; [exact Hx|apply drop_nil]|apply rs_refl].
  - intros z [x [Hx E]]. exists x. split; [exact Hx|exact (rs_trans _ _ _ E (rs_sym _ _ (drop_nil x)))].
  - intros x [z [Hz E]]. exists z. split; [exact Hz|exact (rs_trans _ _ _ E (rs_sym _ _ (drop_nil z)))].
  - intros z Hz. exists z. split; [exists z; split; [exact Hz|apply drop_nil]|apply rs_refl].
Qed.

Lemma pos_of_unique keys i k : NoDup keys -> nth_error keys i = Some k -> pos_of k keys = Some i.
Proof.
  revert i. induction keys as [|d keys IH]; intros i ND E; [destruct i; discriminate|].
  inversion ND as [|? ? Nd ND']; subst. simpl. destruct i as [|i]; simpl in E.
  - inversion E; subst. rewrite String.eqb_refl. reflexivity.
  - destruct (String.eqb k d) eqn:Ec.
    + apply String.eqb_eq in Ec. subst. exfalso. apply Nd. apply nth_error_In in E. exact E.
    + rewrite (IH i ND' E). reflexivity.
Qed.

Lemma distinct_mapM {A} (g : A -> option row) (kvs : list A) out :
  NoDup kvs -> mapM g kvs = Some out ->
  (forall kv kv' o o', In kv kvs -> In kv' kvs -> g kv = Some o -> g kv' = Some o' -> row_same o o' -> kv = kv') ->
  distinct out.
Proof.
  intros ND E X. apply mapM_Forall2 in E. revert ND X. induction E as [|kv o kvs out Eo Fr IH]; intros ND X; [constructor|].
  inversion ND as [|? ? Nk ND']; subst. constructor.
  - apply Forall_forall. intros o' Ho' Eq. destruct (Forall2_in_r _ _ _ o' Fr Ho') as [kv' [Hk' Eo']].
    apply Nk. rewrite (X kv kv' o o' (or_introl eq_refl) (or_intror Hk') Eo Eo' Eq). exact Hk'.
  - apply IH; auto. intros a a' p p' Ha Ha' Ep Ep' Eq. exact (X a a' p p' (or_intror Ha) (or_intror Ha') Ep Ep' Eq).
Qed.

Lemma lookup_keys keys (kv : list V) (rest : row) k i :
  List.length kv = List.length keys -> pos_of k keys = Some i -> lookup (combine keys kv ++ rest)%list k = nth_error kv i.
Proof.
  intros L Pk. rewrite lookup_app, (lookup_combine keys kv k L), Pk.
  destruct (nth_error kv i) as [v|] eqn:Ev; [reflexivity|]. exfalso.
  apply nth_error_None in Ev. pose proof (pos_of_lt _ _ _ Pk). lia.
Qed.

Lemma gstream_distinct (a : list row) keys aggs out :
  NoDup keys -> gstream H h a keys aggs = Some out -> distinct out.
Proof.
  intros NK E. unfold gstream in E. apply bind_some in E as [ks [Eks E]].
  remember (match keys with [] => [[]] | _ :: _ => dedup (tuple_eqb H) ks end) as kvs eqn:Ekv.
  assert (Lk : forall kv, In kv kvs -> List.length kv = List.length keys).
  { intros kv Hkv. destruct keys as [|k0 keys']; subst kvs.
    - destruct Hkv as [<-|[]]. reflexivity.
    - rewrite (dedup_In _ (tuple_eqb_sound H)) in Hkv. apply mapM_Forall2 in Eks.
      destruct (Forall2_in_r _ _ _ kv Eks Hkv) as [x [_ Ex]]. unfold key_of in Ex. exact (mapM_length _ _ _ Ex). }
  assert (Nk : NoDup kvs).
  { destruct keys; subst kvs; [repeat constructor; simpl; tauto|apply dedup_NoDup, tuple_eqb_iff]. }
  apply (distinct_mapM _ _ out Nk E).
  intros kv kv' o o' Hkv Hkv' Eo Eo' Same.
  apply bind_some in Eo as [avs [_ Eo]]. apply bind_some in Eo' as [avs' [_ Eo']]. inversion Eo; inversion Eo'; subst.
  pose proof (Lk kv Hkv) as L. pose proof (Lk kv' Hkv') as L'.
  apply nth_error_ext. intros i. destruct (nth_error keys i) as [k|] eqn:Ei.
  + pose proof (pos_of_unique keys i k NK Ei) as Pk. specialize (Same k).
    rewrite (lookup_keys keys kv _ k i L Pk), (lookup_keys keys kv' _ k i L' Pk) in Same. exact Same.
  + apply nth_error_None in Ei. rewrite !(proj2 (nth_error_None _ i)) by lia. reflexivity.
Qed.

(** *** Union *)

Lemma union_sound u (arms : list (list row)) os X l :
  find_union P (map Some os) = Some u -> Forall2 (fun a o => sup_eq a (view o X)) arms os -> l = List.concat arms ->
  sup_eq l (view u X).
Proof.
  intros Eu F2 ->. unfold find_union in Eu.
  assert (Eo : mapM (fun o : option string => o) (map Some os) = Some os) by (clear; induction os; simpl; auto; rewrite IHos; reflexivity).
  rewrite Eo in Eu. destruct (find _ (Physical.ph_defs P)) as [d|] eqn:Ef; [|discriminate].
  simpl in Eu. inversion Eu; subst u. apply find_some in Ef as [Hd Ed].
  assert (Char : forall z, prel (Physical.d_name d) z <-> exists o, In o os /\ prel o z).
  { intros z. rewrite (prel_fix _ d z (pdef_of d Hd)).
    destruct (Physical.d_op d) as [| | | | | | | | | |w f rs og|]; try discriminate; simpl.
    assert (rs = os).
    { clear -Ed. revert os Ed. induction rs as [|x rs IH]; intros [|y os] E; simpl in E; try discriminate; auto.
      apply andb_true_iff in E as [E1 E2]. apply String.eqb_eq in E1. subst. f_equal. auto. }
    subst rs. rewrite any_P_iff. reflexivity. }
  split.
  - intros y Hy. apply in_concat in Hy as [a [Ha Hy]]. destruct (Forall2_in_l _ _ _ a F2 Ha) as [o [Ho [A _]]].
    destruct (A y Hy) as [z [Hz E]]. exists z. split; [apply Char; exists o; auto|exact E].
  - intros y [z [Hz E]]. apply Char in Hz as [o [Ho Hz]]. destruct (Forall2_in_r _ _ _ o F2 Ho) as [a [Ha [_ B]]].
    destruct (B y (ex_intro _ z (conj Hz E))) as [y' [Hy' E']]. exists y'. split; [|exact E'].
    apply in_concat. exists a. auto.
Qed.

(** ** The checker *)

(** [inl (u, X)]: in the fragment, standing for a Physical result whose
    rows the stream carries without the dead columns [X], distinct when [u];
    [inr reason]: rejected or outside the fragment. *)
Definition vres : Type := ((bool * list string) + string)%type.

Definition vbind (r : vres) (k : bool * list string -> vres) : vres := match r with inl p => k p | inr m => inr m end.

(** A semi step's realization tests its Physical key, its meaning
    compatibility ([Sequence.rowfn]); they agree when the key is the common
    heading (PH-H-Keys), required here for every semi step of a path. *)
Definition path_keys (s0 r : string) : bool :=
  match path_to P (List.length (Physical.ph_defs P)) s0 r with
  | Some p => forallb (fun n => match pop n with
                               | Some (Physical.PSemi _ K l b) => PhysicalKeys.key_is_common Hs K l b
                               | _ => true
                               end) p
  | None => false
  end.

Definition path_check (D : list (string * sinfo)) (r : string) (t0 : sterm) (p0 : bool * list string) : vres :=
  match fst (stands P D t0) with
  | Some s0 =>
      match path_ops P s0 r with
      | Some ops =>
          if forallb (avoids (snd p0)) ops then
            if path_keys s0 r then inl (fst p0 && forallb (inj_op (snd p0)) ops, trim r (snd p0))
            else inr ("the row path from `" ++ s0 ++ "` to `" ++ r ++ "` has a semi step whose key is not the common heading")
          else inr ("the row path from `" ++ s0 ++ "` to `" ++ r ++ "` reads a column the stream has dropped")
      | None => inr ("`" ++ r ++ "` is not a row path of single-input operators from `" ++ s0 ++ "`")
      end
  | None => inr ("the input of `" ++ r ++ "` stands for no Physical result")
  end.

Definition all_same (s : string) (os : list (option string)) : bool :=
  forallb (fun o => match o with Some s' => String.eqb s s' | None => false end) os.

(** Every arm checked, every arm without the same columns [X]; distinct
    when every arm is. *)
Fixpoint conj_res (X : list string) (rs : list vres) : vres :=
  match rs with
  | [] => inl (true, X)
  | r :: rs' =>
      vbind r (fun p => if same_set (snd p) X then vbind (conj_res X rs') (fun q => inl (fst p && fst q, X))
                        else inr "the arms have dropped different columns")
  end.

Definition first_dead (rs : list vres) : list string := match rs with inl p :: _ => snd p | _ => [] end.

(** A provider's build stream ([build_run]): an earlier definition named
    [b] must stand for [b]; otherwise [rows b]. *)
Definition build_check (C : list (string * (bool * list string))) (D : list (string * sinfo)) (b : string) : vres :=
  match assoc C b with
  | Some pb =>
      match assoc D b with
      | Some (Some s, _) => if String.eqb s b then inl pb
                            else inr ("the definition `" ++ b ++ "` read as a provider stands for `" ++ s ++ "`")
      | _ => inr ("the definition `" ++ b ++ "` read as a provider stands for no Physical result")
      end
  | None => match pdef b with
            | Some _ => inl (rows_uniq b, [])
            | None => inr ("provider `" ++ b ++ "` names no Physical result")
            end
  end.

Fixpoint chk (C : list (string * (bool * list string))) (D : list (string * sinfo)) (t : sterm) {struct t} : vres :=
  match t with
  | SRows r => match pdef r with Some _ => inl (rows_uniq r, []) | None => inr ("rows `" ++ r ++ "` names no Physical result") end
  | SRef x => match assoc C x with Some p => inl p | None => inr ("`" ++ x ++ "` names no earlier definition") end
  | SMap r t0 => vbind (chk C D t0) (path_check D r t0)
  | SCompact r t0 =>
      match t0 with
      | SLookup b K t1 =>
          vbind (chk C D t1) (fun p1 => vbind (build_check C D b) (fun pb =>
            match fst (stands P D t1), pop r with
            | Some l, Some o =>
                match membership_dead o b K l with
                | Some Dx =>
                    if disjoint K (snd p1) && disjoint K (snd pb) then inl (fst p1, trim r (snd p1 ++ Dx))
                    else inr ("compact `" ++ r ++ "`: the key reads a column a stream has dropped")
                | None => inr ("compact `" ++ r ++ "`: the lookup is not its Physical membership read")
                end
            | _, _ => inr ("compact `" ++ r ++ "`: no membership read")
            end))
      | _ =>
          vbind (chk C D t0) (fun p0 =>
            match pop r with
            | Some (Physical.PSelect _ _ _ _) => path_check D r t0 p0
            | _ => inr ("compact `" ++ r ++ "` names no Physical select")
            end)
      end
  | SFlatten t0 =>
      match t0 with
      | SLookup b K t1 =>
          vbind (chk C D t1) (fun p1 => vbind (build_check C D b) (fun pb =>
            match fst (stands P D t1) with
            | Some l =>
                match find_join P b K l with
                | Some j =>
                    if PhysicalKeys.key_is_common Hs K l b then
                      if apart (snd p1) (snd pb) l b then inl (fst p1 && fst pb, trim j (snd p1 ++ snd pb))
                      else inr ("flatten: a column dropped from `" ++ l ++ "` or `" ++ b ++ "` belongs to the other side")
                    else inr ("flatten: key of `" ++ b ++ "` is not the common heading")
                | None => inr ("flatten: no Physical probe or merge reads `" ++ b ++ "` from `" ++ l ++ "`")
                end
            | None => inr "flatten: the lookup input stands for no Physical result"
            end))
      | _ => chk C D t0
      end
  | SLookup _ _ _ => inr "an unflattened lookup is not a relation"
  | SFold _ _ => inr "fold is outside the certified fragment (D2)"
  | STile _ t0 | SPartition _ _ t0 => chk C D t0
  | SGroup r t0 =>
      vbind (chk C D t0) (fun p0 =>
        match fst (stands P D t0), pop r with
        | Some s, Some (Physical.PGroup s' keys _) =>
            match snd p0 with
            | [] =>
                if fst p0 && String.eqb s s' && nodupb keys then inl (true, [])
                else inr ("group `" ++ r ++ "` does not read a distinct stream of its Physical input")
            | _ :: _ => inr ("group `" ++ r ++ "` reads a stream that has dropped columns")
            end
        | _, _ => inr ("group `" ++ r ++ "` names no Physical group over its input")
        end)
  | SCanon t0 => vbind (chk C D t0) (fun p0 => inl (fst p0 || executes P F D t0, snd p0))
  | SStore t0 => chk C D t0
  | SChoose arms =>
      match map (fun a => fst (stands P D a)) arms with
      | Some s :: os =>
          if all_same s os then conj_res (first_dead (map (chk C D) arms)) (map (chk C D) arms)
          else inr "choose: arms stand for different results"
      | _ => inr "choose: the first arm stands for no Physical result"
      end
  | SUnion arms =>
      vbind (conj_res (first_dead (map (chk C D) arms)) (map (chk C D) arms))
        (fun p => match fst (stands P D (SUnion arms)) with
                  | Some u => inl (false, trim u (snd p))
                  | None => inr "union arms match no Physical union"
                  end)
  end.

Fixpoint chk_defs (C : list (string * (bool * list string))) (D : list (string * sinfo)) (ds : list (string * sterm))
  : (list (string * (bool * list string)) * list (string * sinfo)) + string :=
  match ds with
  | [] => inl (C, D)
  | (n, t) :: ds' =>
      match chk C D t with
      | inl p => chk_defs ((n, p) :: C) ((n, stands P D t) :: D) ds'
      | inr m => inr ("`" ++ n ++ "`: " ++ m)
      end
  end.

(** [None]: the program's answer is Physical's returned result, duplicate-free
    unless [consumer canonical].  The head reads no dropped column. *)
Definition seq_check (Q : sprogram) : option string :=
  match chk_defs [] [] (sq_defs Q) with
  | inr m => Some m
  | inl (C, D) =>
      match last_name Q with
      | None => Some "an empty Sequence program"
      | Some n =>
          match assoc C n, assoc D n with
          | Some (u, X), Some (Some out, _) =>
              if negb (String.eqb out (Physical.ph_output P)) then
                Some ("the final definition stands for `" ++ out ++ "`, not the returned result `" ++ Physical.ph_output P ++ "` (BE-Output)")
              else if negb (disjoint (Physical.ph_head P) X) then
                Some "the head reads a column the final stream has dropped"
              else if head_dedup P || Physical.ph_consumer_canonical P then None
              else if u && match assoc Hs out with
                           | Some hs => forallb (fun k => mem k (Physical.ph_head P) || mem k X) hs
                           | None => false
                           end
              then None
              else Some "the answer is not proved duplicate-free (BE-Output)"
          | _, _ => Some "the final definition stands for no Physical result"
          end
      end
  end.

(** ** Soundness *)

Section Run.
Hypothesis Sets : db_sets.
Hypothesis Wf : db_wf (Physical.ph_decls P) db = true.

Definition inv (C : list (string * (bool * list string))) (D : list (string * sinfo))
    (Sg : list (string * (list row -> Prop))) : Prop :=
  (forall x p, assoc C x = Some p -> exists s f R, assoc D x = Some (Some s, f) /\ assoc Sg x = Some R /\
    forall l, R l -> sup_eq l (view s (snd p)) /\ (fst p = true -> distinct l)) /\
  (forall x, assoc C x = None -> assoc Sg x = None).

Definition good C D Sg t : Prop :=
  forall p, chk C D t = inl p -> exists s, fst (stands P D t) = Some s /\
    forall l, run H db P F h Sg D t l -> sup_eq l (view s (snd p)) /\ (fst p = true -> distinct l).

Lemma vbind_inl r k p : vbind r k = inl p -> exists p0, r = inl p0 /\ k p0 = inl p.
Proof. destruct r as [p0|m]; simpl; [eauto|discriminate]. Qed.

Lemma stands_eq D t s f : stands P D t = (Some s, f) -> fst (stands P D t) = Some s.
Proof. intros E. rewrite E. reflexivity. Qed.

Lemma path_check_sound C D Sg r t0 p0 p :
  good C D Sg t0 -> chk C D t0 = inl p0 -> path_check D r t0 p0 = inl p ->
  fst (stands P D t0) <> None /\
  forall l, (exists l0, run H db P F h Sg D t0 l0 /\
               match fst (stands P D t0) with
               | Some s0 => match path_ops P s0 r with Some ops => map_run H db P h ops l0 l | None => False end
               | None => False
               end) -> sup_eq l (view r (snd p)) /\ (fst p = true -> distinct l).
Proof.
  intros G E0 Ep. destruct (G p0 E0) as [s [Es Hs0]]. unfold path_check in Ep.
  destruct (fst (stands P D t0)) as [s0|] eqn:St; try discriminate. inversion Es; subst s0.
  destruct (path_ops P s r) as [ops|] eqn:Eo; [|discriminate].
  destruct (forallb (avoids (snd p0)) ops) eqn:Av; [|discriminate].
  destruct (path_keys s r); [|discriminate]. inversion Ep; subst p. cbn [fst snd].
  split; [discriminate|]. intros l [l0 [R0 M]].
  destruct (Hs0 l0 R0) as [S0 D0].
  destruct (map_sound s r ops (snd p0) l0 l Eo Av S0 M) as [S1 D1]. split; [exact (sup_eq_trim l r _ S1)|].
  intros U. apply andb_true_iff in U as [U1 U2]. exact (D1 (D0 U1) U2).
Qed.

Lemma stands_compact D r t0 :
  (forall b K t1, t0 <> SLookup b K t1) ->
  fst (stands P D (SCompact r t0)) = option_map (fun _ => r) (fst (stands P D t0)).
Proof. intros N. destruct t0; try reflexivity. exfalso. eapply N. reflexivity. Qed.

Lemma build_sound C D Sg b pb lb : inv C D Sg -> build_check C D b = inl pb -> build_run H db P h Sg b lb ->
  sup_eq lb (view b (snd pb)) /\ (fst pb = true -> distinct lb).
Proof.
  intros [I1 I2] E. unfold build_check, build_run in *. destruct (assoc C b) as [q|] eqn:Eb.
  - destruct (I1 b q Eb) as [s [f [R [Ed [Es Hs0]]]]]. rewrite Ed in E. rewrite Es.
    destruct (String.eqb s b) eqn:Esb; [|discriminate]. apply String.eqb_eq in Esb. subst s.
    inversion E; subst pb. exact (Hs0 lb).
  - rewrite (I2 b Eb). destruct (pdef b); [|discriminate]. inversion E; subst pb. cbn [fst snd].
    intros Rb. destruct (rows_sound b lb Sets Wf Rb) as [S U]. exact (conj (sup_eq_view_nil lb b S) U).
Qed.

(** The arms of a [choose] or [union]: each checked arm, without the
    columns [X]. *)
Lemma conj_res_sound C D Sg (X : sterm -> Prop) ts Y : forall q,
  Forall (fun t => good C D Sg t /\ X t) ts -> conj_res Y (map (chk C D) ts) = inl q ->
  snd q = Y /\ forall t, In t ts -> exists s, fst (stands P D t) = Some s /\
    forall l, run H db P F h Sg D t l -> sup_eq l (view s Y) /\ (fst q = true -> distinct l).
Proof.
  induction ts as [|b ts IHts]; intros q Fa Eg.
  - inversion Eg; subst q. split; [reflexivity|intros t []].
  - inversion Fa as [|? ? [Gb _] Fa']; subst. cbn [map conj_res] in Eg.
    apply vbind_inl in Eg as [pb [Eb Eg]]. destruct (same_set (snd pb) Y) eqn:Ss; [|discriminate].
    apply vbind_inl in Eg as [pr [Er Eg]]. inversion Eg; subst q. cbn [fst snd].
    destruct (IHts pr Fa' Er) as [_ Hr]. split; [reflexivity|].
    intros t [<-|Ht].
    + destruct (Gb pb Eb) as [s [Es Hs0]]. exists s. split; [exact Es|]. intros l Rl. destruct (Hs0 l Rl) as [S1 D1].
      split; [exact (sup_eq_iff l _ _ (fun y => view_same_set s _ _ y Ss) S1)|].
      intros U. apply andb_true_iff in U as [U _]. exact (D1 U).
    + destruct (Hr t Ht) as [s [Es Hs0]]. exists s. split; [exact Es|]. intros l Rl. destruct (Hs0 l Rl) as [S1 D1].
      split; [exact S1|]. intros U. apply andb_true_iff in U as [_ U]. exact (D1 U).
Qed.

Lemma chk_sound C D Sg : inv C D Sg -> forall t,
  good C D Sg t /\ match t with SLookup _ _ t1 => good C D Sg t1 | _ => True end.
Proof.
  intros I. induction t as [r|x|r t0 IH|r t0 IH|t0 IH|b K t0 IH|n t0 IH|K p t0 IH|m t0 IH|r t0 IH|t0 IH|t0 IH|arms IH|arms IH]
    using sterm_ind'; split; try exact I0; try exact I; try (exact (proj1 IH)); try trivial;
    unfold good; intros q Ec; simpl in Ec.
  - (* rows *)
    destruct (pdef r) as [d|] eqn:Ed; [|discriminate]. inversion Ec; subst q.
    exists r. split; [simpl; rewrite Ed; reflexivity|]. intros l Rl.
    destruct (rows_sound r l Sets Wf Rl) as [S U]. exact (conj (sup_eq_view_nil l r S) U).
  - (* ref *)
    destruct (assoc C x) as [q'|] eqn:Ex; [|discriminate]. inversion Ec; subst q'.
    destruct (proj1 I x q Ex) as [s [f [R [Ed [Es Hs0]]]]]. exists s. split; [simpl; rewrite Ed; reflexivity|].
    intros l Rl. simpl in Rl. rewrite Es in Rl. exact (Hs0 l Rl).
  - (* map *)
    apply vbind_inl in Ec as [p0 [E0 Ep]].
    destruct (path_check_sound C D Sg r t0 p0 q (proj1 IH) E0 Ep) as [Ns Hp].
    exists r. split; [simpl; destruct (fst (stands P D t0)); [reflexivity|contradiction]|].
    intros l Rl. exact (Hp l Rl).
  - (* compact *)
    destruct IH as [G0 G1]. destruct t0 as [| | | | |b K t1| | | | | | | |]; simpl in G1;
      try (apply vbind_inl in Ec as [p0 [E0 _]]; simpl in E0; discriminate E0);
      try (apply vbind_inl in Ec as [p0 [E0 Ep]];
           destruct (pop r) as [[| |c s' e cs| | | | | | | | |]|] eqn:Er; try discriminate;
           destruct (path_check_sound C D Sg r _ p0 q G0 E0 Ep) as [Ns Hp];
           exists r; split; [rewrite stands_compact by (intros ? ? ? Ex; discriminate Ex);
                             destruct (fst (stands P D _)); [reflexivity|contradiction]|];
           intros l Rl; exact (Hp l Rl)).
    apply vbind_inl in Ec as [p1 [E1 Em]]. apply vbind_inl in Em as [pb [Eb Em]].
    destruct (G1 p1 E1) as [l' [El Hl']].
    destruct (pop r) as [o|] eqn:Eo; destruct (fst (stands P D t1)) as [ls|] eqn:St; try discriminate.
    inversion El; subst ls.
    destruct (membership_dead o b K l') as [Dx|] eqn:Ok; [|discriminate].
    destruct (disjoint K (snd p1) && disjoint K (snd pb)) eqn:Dk; [|discriminate].
    apply andb_true_iff in Dk as [Dl Db]. inversion Em; subst q. cbn [fst snd].
    exists r. split; [simpl; rewrite St; reflexivity|].
    intros l [l0 [lb [R0 [Rb M]]]]. rewrite Eo in M.
    destruct (Hl' l0 R0) as [S0 D0]. destruct (build_sound C D Sg b pb lb I Eb Rb) as [Sb _].
    assert (M' : match o with
                 | Physical.PSemi _ _ _ _ | Physical.PProbe _ _ _ _ => l = filter (fun x => existsb (agreeb H K x) lb) l0
                 | Physical.PAnti _ _ _ _ => l = filter (fun x => negb (existsb (agreeb H K x) lb)) l0
                 | _ => False
                 end) by (destruct o; exact M).
    destruct (membership_sound r o b K l' (snd p1) (snd pb) Dx l0 lb l Eo Ok Dl Db S0 Sb M') as [S1 D1].
    split; [exact (sup_eq_trim l r _ S1)|]. intros U. exact (D1 (D0 U)).
  - (* flatten *)
    destruct IH as [G0 G1]. destruct t0 as [| | | | |b K t1| | | | | | | |];
      try (destruct (G0 q Ec) as [s [Es Hs0]]; exists s; split; [exact Es|]; intros l Rl; exact (Hs0 l Rl)).
    simpl in G1. apply vbind_inl in Ec as [p1 [E1 Em]]. apply vbind_inl in Em as [pb [Eb Em]].
    destruct (G1 p1 E1) as [l' [El Hl']].
    destruct (fst (stands P D t1)) as [ls|] eqn:St; try discriminate. inversion El; subst ls.
    destruct (find_join P b K l') as [j|] eqn:Ej; [|discriminate].
    destruct (PhysicalKeys.key_is_common Hs K l' b) eqn:Kc; [|discriminate].
    destruct (apart (snd p1) (snd pb) l' b) eqn:Ap; [|discriminate]. inversion Em; subst q. cbn [fst snd].
    exists j. split; [simpl; rewrite St; simpl; exact Ej|].
    intros l [l0 [lb [R0 [Rb ->]]]].
    destruct (Hl' l0 R0) as [S0 D0]. destruct (build_sound C D Sg b pb lb I Eb Rb) as [Sb Db].
    destruct (flatten_sound j b K l' (snd p1) (snd pb) l0 lb _ Ej Kc Ap S0 Sb eq_refl) as [S1 D1].
    split; [exact (sup_eq_trim _ j _ S1)|]. intros U. apply andb_true_iff in U as [U1 U2]. exact (D1 (D0 U1) (Db U2)).
  - (* lookup *) discriminate.
  - (* tile *)
    destruct (proj1 IH q Ec) as [s [Es Hs0]]. exists s. split; [exact Es|].
    intros l [l0 [R0 Pm]]. destruct (Hs0 l0 R0) as [S0 D0].
    split; [exact (sup_eq_perm l l0 _ Pm S0)|]. intros U. exact (distinct_perm l l0 Pm (D0 U)).
  - (* partition *)
    destruct (proj1 IH q Ec) as [s [Es Hs0]]. exists s. split; [exact Es|].
    intros l [l0 [R0 Pm]]. destruct (Hs0 l0 R0) as [S0 D0].
    split; [exact (sup_eq_perm l l0 _ Pm S0)|]. intros U. exact (distinct_perm l l0 Pm (D0 U)).
  - (* fold *) discriminate.
  - (* group *)
    apply vbind_inl in Ec as [p0 [E0 Eg]].
    destruct (proj1 IH p0 E0) as [s [Es Hs0]].
    destruct (pop r) as [[| | | | | | | | | | |s' keys aggs]|] eqn:Er;
      destruct (fst (stands P D t0)) as [s1|] eqn:St; try discriminate. inversion Es; subst s1.
    destruct p0 as [u0 [|x0 X0]]; cbn [fst snd] in Eg, Hs0; [|discriminate].
    destruct (u0 && String.eqb s s' && nodupb keys) eqn:Ok; [|discriminate]. inversion Eg; subst q.
    apply andb_true_iff in Ok as [Ok Nk]. apply andb_true_iff in Ok as [U0 Es']. apply String.eqb_eq in Es'. subst s'.
    apply nodupb_spec in Nk. cbn [fst snd].
    exists r. split; [simpl; rewrite St; reflexivity|].
    intros l [l0 [R0 M]]. rewrite Er in M. destruct (Hs0 l0 R0) as [S0 D0]. specialize (D0 U0).
    rewrite (gstream_interp l0 keys aggs D0) in M.
    pose proof (group_interp_sound H h (fun x => In x l0) l0 keys aggs l (fun _ => iff_refl _) M) as G.
    assert (Ex : forall z, In z l <-> prel r z).
    { intros z. rewrite G, (group_view l0 s keys aggs z S0), (prel_op r _ z Er). reflexivity. }
    split.
    + apply sup_eq_view_nil. split; [intros z Hz; apply Ex; exact Hz|intros z Hz; exists z; split; [apply Ex; exact Hz|apply rs_refl]].
    + intros _. rewrite <- (gstream_interp l0 keys aggs D0) in M. exact (gstream_distinct l0 keys aggs l Nk M).
  - (* canon *)
    apply vbind_inl in Ec as [p0 [E0 Ek]]. inversion Ek; subst q. cbn [fst snd].
    destruct (proj1 IH p0 E0) as [s [Es Hs0]]. exists s. split; [exact Es|].
    intros l [l0 [R0 M]]. destruct (Hs0 l0 R0) as [S0 D0].
    destruct (executes P F D t0) eqn:Ex.
    + split; [exact (sup_eq_dedup l0 l _ S0 M)|]. intros _. exact (proj2 (proj2 M)).
    + rewrite orb_false_r. destruct M as [Pm|M].
      * split; [exact (sup_eq_perm l l0 _ Pm S0)|]. intros U. exact (distinct_perm l l0 Pm (D0 U)).
      * split; [exact (sup_eq_dedup l0 l _ S0 M)|]. intros _. exact (proj2 (proj2 M)).
  - (* store *)
    destruct (proj1 IH q Ec) as [s [Es Hs0]]. exists s. split; [exact Es|].
    intros l [l0 [R0 [El|[_ M]]]]; [subst l; exact (Hs0 l0 R0)|]. destruct (Hs0 l0 R0) as [S0 D0].
    split; [exact (sup_eq_dedup l0 l _ S0 M)|]. intros _. exact (proj2 (proj2 M)).
  - (* choose *)
    destruct arms as [|a rest]; [discriminate|].
    cbn [map] in Ec. destruct (fst (stands P D a)) as [s|] eqn:Esa; [|discriminate].
    destruct (all_same s (map (fun a => fst (stands P D a)) rest)) eqn:As; [|discriminate].
    destruct (conj_res_sound C D Sg _ (a :: rest) _ q IH Ec) as [Eq Arms].
    assert (Ss : forall t, In t (a :: rest) -> fst (stands P D t) = Some s).
    { intros t [<-|Ht]; [exact Esa|]. unfold all_same in As. rewrite forallb_forall in As.
      specialize (As (fst (stands P D t)) (in_map _ _ _ Ht)). destruct (fst (stands P D t)) as [s'|]; [|discriminate].
      apply String.eqb_eq in As. subst. reflexivity. }
    exists s. split; [simpl; exact Esa|].
    intros l Rl.
    assert (Hin : forall ts, (fix any_run (ts : list sterm) : Prop :=
                                match ts with [] => False | a :: rest => run H db P F h Sg D a l \/ any_run rest end) ts ->
                             exists t, In t ts /\ run H db P F h Sg D t l).
    { induction ts as [|b ts IHts]; simpl; [tauto|].
      intros [R|R]; [exists b; auto|destruct (IHts R) as [t [Ht Rt]]; exists t; auto]. }
    destruct (Hin (a :: rest) Rl) as [t [Ht Rt]]. destruct (Arms t Ht) as [s' [Es' Hs']].
    rewrite (Ss t Ht) in Es'. inversion Es'; subst s'. rewrite Eq. exact (Hs' l Rt).
  - (* union *)
    apply vbind_inl in Ec as [pa [Ea Eu]].
    assert (Hsu : exists s, fst (stands P D (SUnion arms)) = Some s /\ q = (false, trim s (snd pa))).
    { simpl in Eu |- *. destruct (find_union P _) as [s|]; [|discriminate]. inversion Eu. eauto. }
    destruct Hsu as [s [Esu ->]]. cbn [fst snd].
    destruct (conj_res_sound C D Sg _ arms _ pa IH Ea) as [Eq Arms]. rewrite Eq.
    assert (Os : forall ts, (forall t, In t ts -> exists s, fst (stands P D t) = Some s /\
                   forall l, run H db P F h Sg D t l -> sup_eq l (view s (first_dead (map (chk C D) arms))) /\ (fst pa = true -> distinct l)) ->
              exists os, (fix go (l : list sterm) := match l with [] => [] | b :: l' => fst (stands P D b) :: go l' end) ts = map Some os /\
                forall ls, (fix all_run (ts : list sterm) : list row -> Prop :=
                              match ts with
                              | [] => fun l => l = []
                              | a :: rest => fun l => exists l1 l2, run H db P F h Sg D a l1 /\ all_run rest l2 /\ l = (l1 ++ l2)%list
                              end) ts ls ->
                  exists ss, Forall2 (fun a o => sup_eq a (view o (first_dead (map (chk C D) arms)))) ss os /\ ls = List.concat ss).
    { induction ts as [|b ts IHts]; intros Hts.
      - exists []. split; [reflexivity|]. intros ls ->. exists []. split; [constructor|reflexivity].
      - destruct (Hts b (or_introl eq_refl)) as [sb [Esb Hsb]].
        destruct (IHts (fun t Ht => Hts t (or_intror Ht))) as [os [Eos Hos]].
        exists (sb :: os). split; [simpl; rewrite Esb, Eos; reflexivity|].
        intros ls [l1 [l2 [R1 [R2 ->]]]]. destruct (Hos l2 R2) as [ss [F2 ->]].
        exists (l1 :: ss). split; [constructor; [exact (proj1 (Hsb l1 R1))|exact F2]|reflexivity]. }
    destruct (Os arms Arms) as [os [Eos Hos]].
    exists s. split; [exact Esu|]. intros l Rl.
    destruct (Hos l Rl) as [ss [F2 ->]].
    simpl in Esu. rewrite Eos in Esu.
    split; [exact (sup_eq_trim _ s _ (union_sound s ss os _ _ Esu F2 eq_refl))|discriminate].
Qed.

End Run.

Section Final.
Hypothesis Sets : db_sets.
Hypothesis Wf : db_wf (Physical.ph_decls P) db = true.

Lemma chk_defs_sound ds : forall C D Sg C' D', inv C D Sg -> chk_defs C D ds = inl (C', D') ->
  inv C' D' (fst (run_defs H db P F h Sg D ds)) /\ D' = snd (run_defs H db P F h Sg D ds).
Proof.
  induction ds as [|[n t] ds IH]; simpl; intros C D Sg C' D' I E.
  - inversion E; subst. auto.
  - destruct (chk C D t) as [p|m] eqn:Ec; [|discriminate].
    apply (IH ((n, p) :: C) ((n, stands P D t) :: D) ((n, run H db P F h Sg D t) :: Sg)); [|exact E].
    destruct (proj1 (chk_sound Sets Wf C D Sg I t) p Ec) as [s [Es Hs0]].
    split; intros x; simpl; destruct (String.eqb x n) eqn:Exn.
    + intros p' Ex. inversion Ex; subst p'. exists s, (snd (stands P D t)), (run H db P F h Sg D t).
      destruct (stands P D t) as [o f]. simpl in Es |- *. subst o. auto.
    + exact (proj1 I x).
    + discriminate.
    + exact (proj2 I x).
Qed.

Lemma mapM_same_on {A B} (f g : A -> option B) l u :
  mapM f l = Some u -> mapM g l = Some u -> forall k, In k l -> f k = g k.
Proof.
  revert u. induction l as [|a l IH]; simpl; intros u E1 E2 k Hk; [destruct Hk|].
  apply bind_some in E1 as [b1 [Eb1 E1]]. apply bind_some in E1 as [bs1 [Ebs1 E1]]. inversion E1; subst.
  apply bind_some in E2 as [b2 [Eb2 E2]]. apply bind_some in E2 as [bs2 [Ebs2 E2]]. inversion E2; subst.
  destruct Hk as [<-|Hk]; [congruence|exact (IH bs1 Ebs1 Ebs2 k Hk)].
Qed.

Lemma output_same (x y : row) head : row_same x y -> output h head x = output h head y.
Proof. intros E. unfold output. apply mapM_ext_in. intros n _. rewrite E. reflexivity. Qed.

(** The head reads no dropped column. *)
Lemma output_drop X (z : row) head : disjoint head X = true -> output h head (drop X z) = output h head z.
Proof. intros D. unfold output. apply mapM_ext_in. intros n Hn. rewrite lookup_drop, (disjoint_spec _ _ n D Hn). reflexivity. Qed.

Lemma answers_nodup l us hs :
  distinct l -> (forall x, In x l -> PhysicalKeys.has_heading hs x) -> (forall k, In k hs -> In k (Physical.ph_head P)) ->
  mapM (output h (Physical.ph_head P)) l = Some us -> NoDup us.
Proof.
  intros D Hh Hk E. apply mapM_Forall2 in E. unfold distinct in D. induction E as [|x u l us Eu Fr IH]; [constructor|].
  inversion D as [|? ? Fx D']; subst. constructor; [|apply IH; auto; intros y Hy; apply Hh; right; exact Hy].
  intros Hu. destruct (Forall2_in_r _ _ _ u Fr Hu) as [y [Hy Ey]].
  rewrite Forall_forall in Fx. apply (Fx y Hy).
  apply (same_on_heading hs); [apply Hh; left; reflexivity|apply Hh; right; exact Hy|].
  intros k Kk. pose proof (mapM_same_on _ _ _ _ Eu Ey k (Hk k Kk)) as Ek.
  destruct (proj1 (PhysicalKeys.lookup_dom x k) (proj2 (Hh x (or_introl eq_refl) k) Kk)) as [v Ev].
  destruct (proj1 (PhysicalKeys.lookup_dom y k) (proj2 (Hh y (or_intror Hy) k) Kk)) as [w Ew].
  cbv beta in Ek. rewrite Ev, Ew in Ek |- *. exact Ek.
Qed.

(** The printed rows of an accepted program: every row prints as a row of
    the returned result, every row of the returned result prints as some
    row, and the printed list is duplicate-free unless a head dedup or
    [consumer canonical] is recorded. *)
Lemma seq_check_sound Q : seq_check Q = None ->
  forall n R l, last_name Q = Some n -> assoc (fst (run_defs H db P F h [] [] (sq_defs Q))) n = Some R -> R l ->
  (forall rho, In rho l -> exists z, prel (Physical.ph_output P) z /\
     output h (Physical.ph_head P) rho = output h (Physical.ph_head P) z) /\
  (forall z, prel (Physical.ph_output P) z -> exists rho, In rho l /\
     output h (Physical.ph_head P) rho = output h (Physical.ph_head P) z) /\
  (head_dedup P = false -> Physical.ph_consumer_canonical P = false ->
   forall us, mapM (output h (Physical.ph_head P)) l = Some us -> NoDup us).
Proof.
  unfold seq_check. intros E n R l Ln ER Rl.
  destruct (chk_defs [] [] (sq_defs Q)) as [[C D]|m] eqn:Ecd; [|discriminate].
  rewrite Ln in E.
  assert (I0 : inv [] [] []) by (split; intros x; simpl; [intros p Ex; inversion Ex|reflexivity]).
  destruct (chk_defs_sound (sq_defs Q) [] [] [] C D I0 Ecd) as [I ED].
  destruct (assoc C n) as [[u X]|] eqn:Eu; [|discriminate].
  destruct (assoc D n) as [[[out|] f]|] eqn:Eo; try discriminate.
  destruct (proj1 I n (u, X) Eu) as [s [f' [R' [Ed [Es Hs0]]]]]. rewrite Eo in Ed. inversion Ed; subst s f'.
  rewrite ER in Es. inversion Es; subst R'. destruct (Hs0 l Rl) as [[A B] D0]. cbn [fst snd] in A, B, D0.
  destruct (String.eqb out (Physical.ph_output P)) eqn:Eout; [|discriminate]. apply String.eqb_eq in Eout. subst out.
  cbn [negb] in E. destruct (disjoint (Physical.ph_head P) X) eqn:Dh; [|discriminate]. cbn [negb] in E.
  split; [|split].
  - intros rho Hr. destruct (A rho Hr) as [z [Hz Ez]]. exists z. split; [exact Hz|].
    rewrite (output_same rho _ _ Ez). exact (output_drop X z _ Dh).
  - intros z Hz. destruct (B (drop X z) (view_of _ X z Hz)) as [rho [Hr Ez]]. exists rho. split; [exact Hr|].
    rewrite <- (output_same _ _ _ Ez). exact (output_drop X z _ Dh).
  - intros Hd Cc us Eus. rewrite Hd, Cc in E. simpl in E.
    destruct u; [|discriminate]. destruct (assoc Hs (Physical.ph_output P)) as [hs|] eqn:Ehs; [|discriminate].
    destruct (forallb (fun k => mem k (Physical.ph_head P) || mem k X) hs) eqn:Fa; [|discriminate].
    apply (answers_nodup l us (filter (fun k => negb (mem k X)) hs) (D0 eq_refl)); [| |exact Eus].
    + intros x Hx. exact (view_heading _ hs X x Ehs (A x Hx)).
    + intros k Hk. apply filter_In in Hk as [Hk M]. apply negb_true_iff in M. rewrite forallb_forall in Fa.
      specialize (Fa k Hk). rewrite M, orb_false_r in Fa. apply mem_In. exact Fa.
Qed.

End Final.

End Sem.

Definition seq_validate (P : Physical.program V Rust) (F : sfacts) (Q : sprogram) : option string :=
  if negb (scoped [] (RA.p_defs (Physical.erase P))) then
    Some "Physical results are not defined once, before their readers"
  else match heads [] (RA.p_defs (Physical.erase P)) with
       | None => Some "Physical headings not derived"
       | Some Hs => seq_check P F Hs Q
       end.

Theorem seq_validate_sound (Hfvp : FreeVariablePreservation H) P F Q :
  seq_validate P F Q = None ->
  forall db params ts, db_sets db -> db_wf (Physical.ph_decls P) db = true ->
  seq_answers H db P F Q params ts ->
  (forall t, In t ts <-> Physical.answers_den H db P params t) /\
  (Physical.ph_consumer_canonical P = false -> NoDup ts).
Proof.
  unfold seq_validate. destruct (scoped [] (RA.p_defs (Physical.erase P))) eqn:Sc; [|intros Ex; inversion Ex].
  cbn [negb]. destruct (heads [] (RA.p_defs (Physical.erase P))) as [Hs|] eqn:Eh; [|intros Ex; inversion Ex].
  intros E db params ts Sets Wf [h [g [Ecap [n [R [l [Ln [ER [Rl Out]]]]]]]]].
  destruct (seq_check_sound Hfvp db P F h Hs Sc Eh Sets Wf Q E n R l Ln ER Rl) as [A [B U]].
  unfold Physical.answers_den, RA.answers_den. cbn [Physical.erase RA.p_captures RA.p_decls RA.p_defs RA.p_output RA.p_head].
  destruct Out as [[-> ->]|[-> [us [Eus ->]]]].
  - split; [|intros _; constructor]. intros t. split; [intros []|]. intros [h' [Ec' _]]. congruence.
  - assert (Iu : forall t, In t us <-> Physical.answers_den H db P params t).
    { intros t. unfold Physical.answers_den, RA.answers_den.
      cbn [Physical.erase RA.p_captures RA.p_decls RA.p_defs RA.p_output RA.p_head]. split.
      - intros Ht. apply mapM_Forall2 in Eus. destruct (Forall2_in_r _ _ _ t Eus Ht) as [rho [Hr Er]].
        destruct (A rho Hr) as [z [Hz Ez]].
        exists h. split; [exact Ecap|]. exists z. split; [exact Hz|]. rewrite <- Ez. exact Er.
      - intros [h' [Ec' [rho [Hr Er]]]]. rewrite Ecap in Ec'. inversion Ec'; subst h'.
        destruct (B rho Hr) as [rho' [Hr' Es]]. apply mapM_Forall2 in Eus.
        destruct (Forall2_in_l _ _ _ rho' Eus Hr') as [t' [Ht' Et']].
        rewrite Es in Et'. congruence. }
    destruct (head_dedup P) eqn:Hd.
    + split; [intros t; rewrite (dedup_In _ (tuple_eqb_sound H)); apply Iu|intros _; apply dedup_NoDup, tuple_eqb_iff].
    + split; [exact Iu|]. intros Cc. exact (U eq_refl Cc us Eus).
Qed.

End Validate.
