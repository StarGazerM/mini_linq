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
      backend_ir.tex:280-285).

    [seq_validate_sound]: for every database whose relations are sets of
    tuples of the declared widths, every parameter row and every printed
    answer list [ts] ([Sequence.seq_answers]), [t] is in [ts] iff [t] is a
    Physical answer of [P], and [ts] has no duplicates unless [P] records
    [consumer canonical]. *)

From Stdlib Require Import List String Bool Permutation Arith Lia.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational Group Sequence.
From MiniLinq Require RA Physical PhysicalKeys.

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
Notation rowfn := (rowfn H h).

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
  destruct o as [| |c s' eqs cs|s' e sc|s' [|] y e sc|s' keep| | | | | |]; simpl; intros E; inversion E; subst;
    unfold Sequence.prel; cbn [RA.den_op].
  - split; [intros [Hz C]; exists z; auto|intros [x [Hx [-> C]]]; auto].
  - split; [intros [Hz C]; exists z; auto|intros [x [Hx [-> C]]]; auto].
  - split; [intros [x [vs [v [Hx R]]]]; exists x; split; [exact Hx|exists vs, v; exact R]|intros [x [Hx [vs [v R]]]]; exists x, vs, v; auto].
  - split; [intros [x [v [Hx R]]]; exists x; split; [exact Hx|exists v; exact R]|intros [x [Hx [v R]]]; exists x, v; auto].
  - split; [intros [x [Hx R]]; exists x; auto|intros [x [Hx R]]; exists x; auto].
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
  destruct op as [| | | | s keep|s eqs cs|s e sc|s [|] z e sc| | |]; simpl; try tauto;
    try destruct (fvp_same x x' e E) as [Fv [Ft Fi]].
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
Qed.

(** A step that a distinct stream maps injectively (BE-Alpha's per-position
    map and filter): select and guard keep their row, a scalar bind adds a
    column its input lacks, a projection keeps the whole input heading. *)
Definition inj_op (op : RA.operator V Rust) : bool :=
  match op with
  | RA.Select _ _ _ | RA.Guard _ _ _ => true
  | RA.Bind s false z _ _ => match assoc Hs s with Some hs => negb (mem z hs) | None => false end
  | RA.Project s keep => match assoc Hs s with Some hs => forallb (fun k => mem k keep) hs | None => false end
  | _ => false
  end.

Lemma inj_single op : inj_op op = true -> single_valued op = true.
Proof. destruct op as [| | | | | | |s [|] | | |]; simpl; auto; discriminate. Qed.

Lemma rowfn_inj o s (x x' y y' : row) :
  path_input o = Some s -> inj_op (Physical.erase_op o) = true -> prel s x -> prel s x' ->
  rowfn (Physical.erase_op o) x y -> rowfn (Physical.erase_op o) x' y' -> row_same y y' -> row_same x x'.
Proof.
  destruct o as [| |c s' eqs cs|s' e sc|s' [|] z e sc|s' keep| | | | | |]; simpl; intros Ei Inj Hx Hx'; inversion Ei; subst;
    try discriminate.
  - intros [-> _] [-> _]. auto.
  - intros [-> _] [-> _]. auto.
  - destruct (assoc Hs s) as [hs|] eqn:Ehs; [|discriminate]. apply negb_true_iff in Inj.
    intros [v [_ ->]] [v' [_ ->]] E. apply (same_on_heading hs); [exact (prel_hd s hs x Ehs Hx)|exact (prel_hd s hs x' Ehs Hx')|].
    intros k Hk. specialize (E k). rewrite !lookup_update in E.
    destruct (String.eqb k z) eqn:Ek; [|exact E]. apply String.eqb_eq in Ek. subst.
    apply mem_In in Hk. rewrite Hk in Inj. discriminate.
  - destruct (assoc Hs s) as [hs|] eqn:Ehs; [|discriminate]. rewrite forallb_forall in Inj.
    intros -> -> E. apply (same_on_heading hs); [exact (prel_hd s hs x Ehs Hx)|exact (prel_hd s hs x' Ehs Hx')|].
    intros k Hk. specialize (E k). rewrite !lookup_restrict, (Inj k Hk) in E. exact E.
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

Lemma path_run_in ops : forall x s, path_run H h ops x s -> forall z, In z s <-> path_rel ops x z.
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

Lemma path_run_short ops : forall x s, forallb single_valued ops = true -> path_run H h ops x s -> List.length s <= 1.
Proof.
  induction ops as [|op ops' IH]; simpl; intros x s Sv R; [subst; simpl; lia|].
  apply andb_true_iff in Sv as [S0 Sv]. destruct R as [s1 [ss [[_ L1] [Fr ->]]]].
  specialize (L1 S0). destruct Fr as [|y t s1' ss' Ry F']; simpl; [lia|].
  destruct F' as [|]; simpl in *; [|lia]. rewrite app_nil_r. exact (IH y t Sv Ry).
Qed.

Lemma path_inj pth : forall prev ops, chain prev pth -> ops_of pth ops -> forallb inj_op ops = true ->
  forall x x' z z', prel prev x -> prel prev x' -> path_rel ops x z -> path_rel ops x' z' -> row_same z z' -> row_same x x'.
Proof.
  induction pth as [|r rest IH]; intros prev ops C O Inj x x' z z' Hx Hx' Px Px' E;
    inversion O as [|? op ? ops' Eop O']; subst; simpl in *.
  - subst. exact E.
  - destruct C as [[o [Eo Ei]] C']. pose proof (ops_of_cons r o op Eop Eo) as ->.
    apply andb_true_iff in Inj as [I0 Inj].
    destruct Px as [y [Ry Py]], Px' as [y' [Ry' Py']].
    assert (Hy : prel r y) by (apply (prel_op r o y Eo), (rowfn_den o prev y Ei); eauto).
    assert (Hy' : prel r y') by (apply (prel_op r o y' Eo), (rowfn_den o prev y' Ei); eauto).
    exact (rowfn_inj o prev x x' y y' Ei I0 Hx Hx' Ry Ry' (IH r ops' C' O' Inj y y' z z' Hy Hy' Py Py' E)).
Qed.

Lemma map_sound s0 r ops l0 l :
  path_ops P s0 r = Some ops -> sup_eq l0 (prel s0) -> map_run H h ops l0 l ->
  sup_eq l (prel r) /\ (distinct l0 -> forallb inj_op ops = true -> distinct l).
Proof.
  unfold path_ops. intros Ep S0 [ss [Fr ->]].
  apply bind_some in Ep as [pth [Ept Eops]].
  destruct (path_to_chain _ _ _ _ Ept) as [C L].
  assert (O : ops_of pth ops).
  { apply mapM_Forall2 in Eops. exact Eops. }
  pose proof (path_den pth s0 ops C O) as PD. rewrite L in PD.
  destruct S0 as [A0 B0]. split; [split|].
  - intros z Hz. apply in_concat in Hz as [t [Ht Hz]]. destruct (Forall2_in_r _ _ _ t Fr Ht) as [x [Hx Rx]].
    apply PD. exists x. split; [apply A0; exact Hx|]. apply (path_run_in ops x t Rx). exact Hz.
  - intros z Hz. apply PD in Hz as [x [Hx Px]]. destruct (B0 x Hx) as [x' [Hx' E]].
    destruct (path_rel_same ops x x' z E Px) as [z' [Pz' Ez]].
    destruct (Forall2_in_l _ _ _ x' Fr Hx') as [t [Ht Rt]].
    exists z'. split; [|exact Ez]. apply in_concat. exists t. split; auto. apply (path_run_in ops x' t Rt). exact Pz'.
  - intros D Inj. apply (distinct_concat l0 ss (path_run H h ops) Fr D).
    + intros x t _ Rt. apply distinct_short. apply (path_run_short ops x t); [|exact Rt].
      rewrite forallb_forall in *. intros op Hop. apply inj_single. auto.
    + intros x x' t t' u u' Hx Hx' Rt Rt' Hu Hu' E.
      exact (path_inj pth s0 ops C O Inj x x' u u' (A0 x Hx) (A0 x' Hx')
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

Lemma merge_absorb (x y : row) : (forall k, In k (dom y) -> In k (dom x)) -> merge x y = x.
Proof.
  intros D. unfold merge. rewrite <- (app_nil_r x) at 2. f_equal.
  induction y as [|[k v] y IH]; simpl; [reflexivity|].
  rewrite (proj2 (mem_In k (dom x)) (D k (or_introl eq_refl))). simpl. apply IH.
  intros k' Hk'. apply D. right. exact Hk'.
Qed.

Definition membership_ok (o : Physical.operator V Rust) (b : string) (K : list string) (l : string) : bool :=
  match o with
  | Physical.PSemi _ K' l' b' =>
      String.eqb l l' && String.eqb b b' && same_set K K' && PhysicalKeys.key_is_common Hs K l b
  | Physical.PProbe _ K' l' b' =>
      String.eqb l l' && String.eqb b b' && same_set K K' && PhysicalKeys.key_is_common Hs K l b &&
      match assoc Hs b with Some hb => forallb (fun k => mem k K) hb | None => false end
  | Physical.PAnti _ cols l' b' => String.eqb l l' && String.eqb b b' && same_set K cols
  | _ => false
  end.

Lemma semi_char r o b K l z :
  pop r = Some o -> membership_ok o b K l = true ->
  match o with Physical.PSemi _ _ _ _ | Physical.PProbe _ _ _ _ => True | _ => False end ->
  prel r z <-> prel l z /\ exists y, prel b y /\ RA.agree_den K z y.
Proof.
  intros Eo Ok Kind. rewrite (prel_op r o z Eo).
  destruct o as [| | | | | |c K' l' b'| |c K' l' b'| | |]; try contradiction; simpl in Ok |- *.
  - apply andb_true_iff in Ok as [Ok HK]. apply andb_true_iff in Ok as [Ok Hb].
    apply andb_true_iff in Ok as [Ok _]. apply andb_true_iff in Ok as [El' Eb'].
    apply String.eqb_eq in El', Eb'. subst l' b'.
    destruct (PhysicalKeys.key_is_common_spec _ _ _ _ Hb) as [hl [hb [El [Eb [K1 K2]]]]].
    rewrite Eb in HK. rewrite forallb_forall in HK.
    fold (prel l) (prel b). split.
    + intros [x [y [Hx [Hy [C ->]]]]].
      assert (Hxh := prel_hd l hl x El Hx). assert (Hyh := prel_hd b hb y Eb Hy).
      rewrite merge_absorb; [|intros k Hk; apply Hxh, (proj1 (K1 k (proj1 (mem_In k K) (HK k (proj1 (Hyh k) Hk)))))].
      split; [exact Hx|]. exists y. split; [exact Hy|]. apply (PhysicalKeys.agree_compatible hl hb K x y); auto.
    + intros [Hz [y [Hy A]]]. exists z, y.
      assert (Hxh := prel_hd l hl z El Hz). assert (Hyh := prel_hd b hb y Eb Hy).
      split; [exact Hz|]. split; [exact Hy|]. split; [apply (PhysicalKeys.agree_compatible hl hb K z y); auto|].
      symmetry. apply merge_absorb. intros k Hk. apply Hxh, (proj1 (K1 k (proj1 (mem_In k K) (HK k (proj1 (Hyh k) Hk))))).
  - apply andb_true_iff in Ok as [Ok Hb]. apply andb_true_iff in Ok as [Ok _].
    apply andb_true_iff in Ok as [El' Eb']. apply String.eqb_eq in El', Eb'. subst l' b'.
    destruct (PhysicalKeys.key_is_common_spec _ _ _ _ Hb) as [hl [hb [El [Eb [K1 K2]]]]].
    fold (prel l) (prel b). split.
    + intros [Hz [y [Hy C]]]. split; [exact Hz|]. exists y. split; [exact Hy|].
      apply (PhysicalKeys.agree_compatible hl hb K z y); auto; [exact (prel_hd l hl z El Hz)|exact (prel_hd b hb y Eb Hy)].
    + intros [Hz [y [Hy A]]]. split; [exact Hz|]. exists y. split; [exact Hy|].
      apply (PhysicalKeys.agree_compatible hl hb K z y); auto; [exact (prel_hd l hl z El Hz)|exact (prel_hd b hb y Eb Hy)].
Qed.

Lemma anti_char r c cols l' b' b K l z :
  pop r = Some (Physical.PAnti c cols l' b') -> membership_ok (Physical.PAnti c cols l' b') b K l = true ->
  prel r z <-> prel l z /\ ~ exists y, prel b y /\ RA.agree_den K z y.
Proof.
  intros Eo Ok. rewrite (prel_op r _ z Eo). simpl in Ok |- *.
  apply andb_true_iff in Ok as [Ok Ks]. apply andb_true_iff in Ok as [El Eb].
  apply String.eqb_eq in El, Eb. subst l' b'. fold (prel l) (prel b).
  split; intros [Hz N]; split; auto; intros [y [Hy A]]; apply N; exists y; split; auto;
    [apply (agree_same_set K cols)|apply (agree_same_set K cols)]; auto.
Qed.

Lemma agreeb_iff K (x y : row) : agreeb H K x y = true <-> RA.agree_den K x y.
Proof. apply RA.agree_spec. Qed.

Lemma exists_agree K x lb S :
  sup_eq lb S -> (existsb (agreeb H K x) lb = true <-> exists y, S y /\ RA.agree_den K x y).
Proof.
  intros [A B]. rewrite existsb_exists. split.
  - intros [y [Hy E]]. exists y. split; [apply A; exact Hy|apply agreeb_iff; exact E].
  - intros [y [Sy Ag]]. destruct (B y Sy) as [y' [Hy' E]]. exists y'. split; auto.
    apply agreeb_iff. exact (agree_same K x x y y' (rs_refl x) E Ag).
Qed.

Lemma membership_sound r o b K l l0 lb lout :
  pop r = Some o -> membership_ok o b K l = true -> sup_eq l0 (prel l) -> sup_eq lb (prel b) ->
  match o with
  | Physical.PSemi _ _ _ _ | Physical.PProbe _ _ _ _ => lout = filter (fun x => existsb (agreeb H K x) lb) l0
  | Physical.PAnti _ _ _ _ => lout = filter (fun x => negb (existsb (agreeb H K x) lb)) l0
  | _ => False
  end ->
  sup_eq lout (prel r) /\ (distinct l0 -> distinct lout).
Proof.
  intros Eo Ok S0 Sb Elo.
  destruct S0 as [A0 B0].
  destruct o as [| | | | | |c K' l' b'|c K' l' b'|c K' l' b'|c K' l' b'| |]; try contradiction; subst lout;
    (split; [|apply distinct_filter]).
  - split.
    + intros x Hx. apply filter_In in Hx as [Hx E]. apply (semi_char r _ b K l x Eo Ok I).
      split; [apply A0; exact Hx|]. apply (exists_agree K x lb (prel b) Sb). exact E.
    + intros z Hz. apply (semi_char r _ b K l z Eo Ok I) in Hz as [Hz [y [Hy Ag]]].
      destruct (B0 z Hz) as [x [Hx E]]. exists x. split; [|exact E]. apply filter_In. split; [exact Hx|].
      apply (exists_agree K x lb (prel b) Sb). exists y. split; auto. exact (agree_same K z x y y E (rs_refl y) Ag).
  - split.
    + intros x Hx. apply filter_In in Hx as [Hx E]. apply (semi_char r _ b K l x Eo Ok I).
      split; [apply A0; exact Hx|]. apply (exists_agree K x lb (prel b) Sb). exact E.
    + intros z Hz. apply (semi_char r _ b K l z Eo Ok I) in Hz as [Hz [y [Hy Ag]]].
      destruct (B0 z Hz) as [x [Hx E]]. exists x. split; [|exact E]. apply filter_In. split; [exact Hx|].
      apply (exists_agree K x lb (prel b) Sb). exists y. split; auto. exact (agree_same K z x y y E (rs_refl y) Ag).
  - split.
    + intros x Hx. apply filter_In in Hx as [Hx E]. apply negb_true_iff in E. apply (anti_char r c K' l' b' b K l x Eo Ok).
      split; [apply A0; exact Hx|]. intros Ex. apply (exists_agree K x lb (prel b) Sb) in Ex. congruence.
    + intros z Hz. apply (anti_char r c K' l' b' b K l z Eo Ok) in Hz as [Hz N].
      destruct (B0 z Hz) as [x [Hx E]]. exists x. split; [|exact E]. apply filter_In. split; [exact Hx|].
      apply negb_true_iff. destruct (existsb (agreeb H K x) lb) eqn:Ex; [|reflexivity].
      apply (exists_agree K x lb (prel b) Sb) in Ex as [y [Hy Ag]]. exfalso. apply N. exists y. split; auto.
      exact (agree_same K x z y y (rs_sym _ _ E) (rs_refl y) Ag).
Qed.

(** BE-Bind: [flatten (lookup b [K] t)] is the probe or merge it reads. *)
Lemma flatten_sound j b K l l0 lb lout :
  find_join P b K l = Some j -> PhysicalKeys.key_is_common Hs K l b = true ->
  sup_eq l0 (prel l) -> sup_eq lb (prel b) ->
  lout = flat_map (fun x => map (merge x) (filter (agreeb H K x) lb)) l0 ->
  sup_eq lout (prel j) /\ (distinct l0 -> distinct lb -> distinct lout).
Proof.
  intros Ej Kc [A0 B0] [Ab Bb] ->.
  destruct (PhysicalKeys.key_is_common_spec _ _ _ _ Kc) as [hl [hb [El [Eb [K1 K2]]]]].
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
  split; [split|].
  - intros z Hz. apply in_flat_map in Hz as [x [Hx Hz]]. apply in_map_iff in Hz as [y [<- Hy]].
    apply filter_In in Hy as [Hy Ag]. apply agreeb_iff in Ag. apply Char.
    exists x, y. split; [apply A0; exact Hx|]. split; [apply Ab; exact Hy|].
    split; [apply AC; auto|reflexivity].
  - intros z Hz. apply Char in Hz as [x [y [Hx [Hy [C ->]]]]].
    destruct (B0 x Hx) as [x' [Hx' Ex]]. destruct (Bb y Hy) as [y' [Hy' Ey]].
    exists (merge x' y'). split; [|apply merge_same; auto].
    apply in_flat_map. exists x'. split; auto. apply in_map. apply filter_In. split; auto.
    apply agreeb_iff. exact (agree_same K x x' y y' Ex Ey (proj2 (AC x y Hx Hy) C)).
  - intros D0 Db. rewrite flat_map_concat_map.
    apply (distinct_concat l0 _ (fun x s => s = map (merge x) (filter (agreeb H K x) lb))).
    + clear. induction l0 as [|x l0 IH]; simpl; constructor; auto.
    + exact D0.
    + intros x s Hx ->. apply distinct_map; [apply distinct_filter; exact Db|].
      intros y y' Hy Hy' E. apply filter_In in Hy as [Hy Ag]. apply filter_In in Hy' as [Hy' Ag'].
      apply agreeb_iff in Ag, Ag'.
      apply (same_on_heading hb); [apply Hb, Ab, Hy|apply Hb, Ab, Hy'|]. intros k Hk. specialize (E k).
      rewrite !lookup_merge in E. destruct (lookup x k) as [v|] eqn:Ek.
      * assert (Kk : In k K).
        { apply K2; [apply (Hl x (A0 x Hx)), PhysicalKeys.lookup_dom; eauto|exact Hk]. }
        rewrite <- (Ag k Kk), <- (Ag' k Kk). reflexivity.
      * exact E.
    + intros x x' s s' u u' Hx Hx' -> -> Hu Hu' E.
      apply in_map_iff in Hu as [y [<- Hy]]. apply in_map_iff in Hu' as [y' [<- Hy']].
      apply (same_on_heading hl); [apply Hl, A0, Hx|apply Hl, A0, Hx'|]. intros k Hk. specialize (E k).
      rewrite !lookup_merge in E.
      destruct (proj1 (PhysicalKeys.lookup_dom x k) (proj2 (Hl x (A0 x Hx) k) Hk)) as [v Ev].
      destruct (proj1 (PhysicalKeys.lookup_dom x' k) (proj2 (Hl x' (A0 x' Hx') k) Hk)) as [v' Ev'].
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

Lemma union_sound u (arms : list (list row)) os l :
  find_union P (map Some os) = Some u -> Forall2 (fun a o => sup_eq a (prel o)) arms os -> l = List.concat arms ->
  sup_eq l (prel u).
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
  - intros z Hz. apply in_concat in Hz as [a [Ha Hz]]. destruct (Forall2_in_l _ _ _ a F2 Ha) as [o [Ho [A _]]].
    apply Char. exists o. split; auto.
  - intros z Hz. apply Char in Hz as [o [Ho Hz]]. destruct (Forall2_in_r _ _ _ o F2 Ho) as [a [Ha [_ B]]].
    destruct (B z Hz) as [z' [Hz' E]]. exists z'. split; auto. apply in_concat. exists a. auto.
Qed.

(** ** The checker *)

(** [inl u]: in the fragment, standing for a Physical result, distinct when
    [u]; [inr reason]: rejected or outside the fragment. *)
Definition vres : Type := (bool + string)%type.

Definition vbind (r : vres) (k : bool -> vres) : vres := match r with inl u => k u | inr m => inr m end.

Definition path_check (D : list (string * sinfo)) (r : string) (t0 : sterm) (u0 : bool) : vres :=
  match fst (stands P D t0) with
  | Some s0 =>
      match path_ops P s0 r with
      | Some ops => inl (u0 && forallb inj_op ops)
      | None => inr ("`" ++ r ++ "` is not a row path of single-input operators from `" ++ s0 ++ "`")
      end
  | None => inr ("the input of `" ++ r ++ "` stands for no Physical result")
  end.

Definition all_same (s : string) (os : list (option string)) : bool :=
  forallb (fun o => match o with Some s' => String.eqb s s' | None => false end) os.

(** Every arm checked; distinct when every arm is. *)
Fixpoint conj_res (rs : list vres) : vres :=
  match rs with
  | [] => inl true
  | r :: rs' => vbind r (fun u => vbind (conj_res rs') (fun u' => inl (u && u')))
  end.

(** A provider's build stream ([build_run]): an earlier definition named
    [b] must stand for [b]; otherwise [rows b]. *)
Definition build_check (C : list (string * bool)) (D : list (string * sinfo)) (b : string) : vres :=
  match assoc C b with
  | Some ub =>
      match assoc D b with
      | Some (Some s, _) => if String.eqb s b then inl ub
                            else inr ("the definition `" ++ b ++ "` read as a provider stands for `" ++ s ++ "`")
      | _ => inr ("the definition `" ++ b ++ "` read as a provider stands for no Physical result")
      end
  | None => match pdef b with
            | Some _ => inl (rows_uniq b)
            | None => inr ("provider `" ++ b ++ "` names no Physical result")
            end
  end.

Fixpoint chk (C : list (string * bool)) (D : list (string * sinfo)) (t : sterm) {struct t} : vres :=
  match t with
  | SRows r => match pdef r with Some _ => inl (rows_uniq r) | None => inr ("rows `" ++ r ++ "` names no Physical result") end
  | SRef x => match assoc C x with Some u => inl u | None => inr ("`" ++ x ++ "` names no earlier definition") end
  | SMap r t0 => vbind (chk C D t0) (path_check D r t0)
  | SCompact r t0 =>
      match t0 with
      | SLookup b K t1 =>
          vbind (chk C D t1) (fun u1 => vbind (build_check C D b) (fun _ =>
            match fst (stands P D t1), pop r with
            | Some l, Some o =>
                if membership_ok o b K l then inl u1
                else inr ("compact `" ++ r ++ "`: the lookup is not its Physical membership read")
            | _, _ => inr ("compact `" ++ r ++ "`: no membership read")
            end))
      | _ =>
          vbind (chk C D t0) (fun u0 =>
            match pop r with
            | Some (Physical.PSelect _ _ _ _) => path_check D r t0 u0
            | _ => inr ("compact `" ++ r ++ "` names no Physical select")
            end)
      end
  | SFlatten t0 =>
      match t0 with
      | SLookup b K t1 =>
          vbind (chk C D t1) (fun u1 => vbind (build_check C D b) (fun ub =>
            match fst (stands P D t1) with
            | Some l =>
                match find_join P b K l with
                | Some _ =>
                    if PhysicalKeys.key_is_common Hs K l b then inl (u1 && ub)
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
      vbind (chk C D t0) (fun u0 =>
        match fst (stands P D t0), pop r with
        | Some s, Some (Physical.PGroup s' keys _) =>
            if u0 && String.eqb s s' && nodupb keys then inl true
            else inr ("group `" ++ r ++ "` does not read a distinct stream of its Physical input")
        | _, _ => inr ("group `" ++ r ++ "` names no Physical group over its input")
        end)
  | SCanon t0 => vbind (chk C D t0) (fun u0 => inl (u0 || executes P F D t0))
  | SStore t0 => chk C D t0
  | SChoose arms =>
      match map (fun a => fst (stands P D a)) arms with
      | Some s :: os =>
          if all_same s os then conj_res (map (chk C D) arms)
          else inr "choose: arms stand for different results"
      | _ => inr "choose: the first arm stands for no Physical result"
      end
  | SUnion arms =>
      vbind (conj_res (map (chk C D) arms))
        (fun _ => match fst (stands P D (SUnion arms)) with
                  | Some _ => inl false
                  | None => inr "union arms match no Physical union"
                  end)
  end.

Fixpoint chk_defs (C : list (string * bool)) (D : list (string * sinfo)) (ds : list (string * sterm))
  : (list (string * bool) * list (string * sinfo)) + string :=
  match ds with
  | [] => inl (C, D)
  | (n, t) :: ds' =>
      match chk C D t with
      | inl u => chk_defs ((n, u) :: C) ((n, stands P D t) :: D) ds'
      | inr m => inr ("`" ++ n ++ "`: " ++ m)
      end
  end.

(** [None]: the program's answer is Physical's returned result, duplicate-free
    unless [consumer canonical]. *)
Definition seq_check (Q : sprogram) : option string :=
  match chk_defs [] [] (sq_defs Q) with
  | inr m => Some m
  | inl (C, D) =>
      match last_name Q with
      | None => Some "an empty Sequence program"
      | Some n =>
          match assoc C n, assoc D n with
          | Some u, Some (Some out, _) =>
              if negb (String.eqb out (Physical.ph_output P)) then
                Some ("the final definition stands for `" ++ out ++ "`, not the returned result `" ++ Physical.ph_output P ++ "` (BE-Output)")
              else if head_dedup P || Physical.ph_consumer_canonical P then None
              else if u && match assoc Hs out with
                           | Some hs => forallb (fun k => mem k (Physical.ph_head P)) hs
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

Definition inv (C : list (string * bool)) (D : list (string * sinfo)) (Sg : list (string * (list row -> Prop))) : Prop :=
  (forall x u, assoc C x = Some u -> exists s f R, assoc D x = Some (Some s, f) /\ assoc Sg x = Some R /\
    forall l, R l -> sup_eq l (prel s) /\ (u = true -> distinct l)) /\
  (forall x, assoc C x = None -> assoc Sg x = None).

Definition good C D Sg t : Prop :=
  forall u, chk C D t = inl u -> exists s, fst (stands P D t) = Some s /\
    forall l, run H db P F h Sg D t l -> sup_eq l (prel s) /\ (u = true -> distinct l).

Lemma vbind_inl r k u : vbind r k = inl u -> exists u0, r = inl u0 /\ k u0 = inl u.
Proof. destruct r as [u0|m]; simpl; [eauto|discriminate]. Qed.

Lemma stands_eq D t s f : stands P D t = (Some s, f) -> fst (stands P D t) = Some s.
Proof. intros E. rewrite E. reflexivity. Qed.

Lemma path_check_sound C D Sg r t0 u0 u :
  good C D Sg t0 -> chk C D t0 = inl u0 -> path_check D r t0 u0 = inl u ->
  fst (stands P D t0) <> None /\
  forall l, (exists l0, run H db P F h Sg D t0 l0 /\
               match fst (stands P D t0) with
               | Some s0 => match path_ops P s0 r with Some ops => map_run H h ops l0 l | None => False end
               | None => False
               end) -> sup_eq l (prel r) /\ (u = true -> distinct l).
Proof.
  intros G E0 Ep. destruct (G u0 E0) as [s [Es Hs0]]. unfold path_check in Ep.
  destruct (fst (stands P D t0)) as [s0|] eqn:St; try discriminate. inversion Es; subst s0.
  destruct (path_ops P s r) as [ops|] eqn:Eo; [|discriminate]. inversion Ep; subst u.
  split; [simpl; discriminate|]. intros l [l0 [R0 M]].
  destruct (Hs0 l0 R0) as [S0 D0].
  destruct (map_sound s r ops l0 l Eo S0 M) as [S1 D1]. split; [exact S1|].
  intros U. apply andb_true_iff in U as [U1 U2]. exact (D1 (D0 U1) U2).
Qed.

Lemma stands_compact D r t0 :
  (forall b K t1, t0 <> SLookup b K t1) ->
  fst (stands P D (SCompact r t0)) = option_map (fun _ => r) (fst (stands P D t0)).
Proof. intros N. destruct t0; try reflexivity. exfalso. eapply N. reflexivity. Qed.

Lemma build_sound C D Sg b ub lb : inv C D Sg -> build_check C D b = inl ub -> build_run H db P h Sg b lb ->
  sup_eq lb (prel b) /\ (ub = true -> distinct lb).
Proof.
  intros [I1 I2] E. unfold build_check, build_run in *. destruct (assoc C b) as [u|] eqn:Eb.
  - destruct (I1 b u Eb) as [s [f [R [Ed [Es Hs0]]]]]. rewrite Ed in E. rewrite Es.
    destruct (String.eqb s b) eqn:Esb; [|discriminate]. apply String.eqb_eq in Esb. subst s.
    inversion E; subst ub. exact (Hs0 lb).
  - rewrite (I2 b Eb). destruct (pdef b); [|discriminate]. inversion E; subst ub.
    intros Rb. exact (rows_sound b lb Sets Wf Rb).
Qed.

Lemma chk_sound C D Sg : inv C D Sg -> forall t,
  good C D Sg t /\ match t with SLookup _ _ t1 => good C D Sg t1 | _ => True end.
Proof.
  intros I. induction t as [r|x|r t0 IH|r t0 IH|t0 IH|b K t0 IH|n t0 IH|K p t0 IH|m t0 IH|r t0 IH|t0 IH|t0 IH|arms IH|arms IH]
    using sterm_ind'; split; try exact I0; try exact I; try (exact (proj1 IH)); try trivial;
    unfold good; intros u Ec; simpl in Ec.
  - (* rows *)
    destruct (pdef r) as [d|] eqn:Ed; [|discriminate]. inversion Ec; subst u.
    exists r. split; [simpl; rewrite Ed; reflexivity|]. intros l Rl. exact (rows_sound r l Sets Wf Rl).
  - (* ref *)
    destruct (assoc C x) as [u'|] eqn:Ex; [|discriminate]. inversion Ec; subst u'.
    destruct (proj1 I x u Ex) as [s [f [R [Ed [Es Hs0]]]]]. exists s. split; [simpl; rewrite Ed; reflexivity|].
    intros l Rl. simpl in Rl. rewrite Es in Rl. exact (Hs0 l Rl).
  - (* map *)
    apply vbind_inl in Ec as [u0 [E0 Ep]].
    destruct (path_check_sound C D Sg r t0 u0 u (proj1 IH) E0 Ep) as [Ns Hp].
    exists r. split; [simpl; destruct (fst (stands P D t0)); [reflexivity|contradiction]|].
    intros l Rl. exact (Hp l Rl).
  - (* compact *)
    destruct IH as [G0 G1]. destruct t0 as [| | | | |b K t1| | | | | | | |]; simpl in G1;
      try (apply vbind_inl in Ec as [u0 [E0 _]]; simpl in E0; discriminate E0);
      try (apply vbind_inl in Ec as [u0 [E0 Ep]];
           destruct (pop r) as [[| |c s' e cs| | | | | | | | |]|] eqn:Er; try discriminate;
           destruct (path_check_sound C D Sg r _ u0 u G0 E0 Ep) as [Ns Hp];
           exists r; split; [rewrite stands_compact by (intros ? ? ? Ex; discriminate Ex);
                             destruct (fst (stands P D _)); [reflexivity|contradiction]|];
           intros l Rl; exact (Hp l Rl)).
    apply vbind_inl in Ec as [u1 [E1 Em]]. apply vbind_inl in Em as [ub [Eb Em]].
    destruct (G1 u1 E1) as [l' [El Hl']].
    destruct (pop r) as [o|] eqn:Eo; destruct (fst (stands P D t1)) as [ls|] eqn:St; try discriminate.
    inversion El; subst ls.
    destruct (membership_ok o b K l') eqn:Ok; [|discriminate]. inversion Em; subst u.
    exists r. split; [simpl; rewrite St; reflexivity|].
    intros l [l0 [lb [R0 [Rb M]]]]. rewrite Eo in M.
    destruct (Hl' l0 R0) as [S0 D0]. destruct (build_sound C D Sg b ub lb I Eb Rb) as [Sb _].
    assert (M' : match o with
                 | Physical.PSemi _ _ _ _ | Physical.PProbe _ _ _ _ => l = filter (fun x => existsb (agreeb H K x) lb) l0
                 | Physical.PAnti _ _ _ _ => l = filter (fun x => negb (existsb (agreeb H K x) lb)) l0
                 | _ => False
                 end) by (destruct o; exact M).
    destruct (membership_sound r o b K l' l0 lb l Eo Ok S0 Sb M') as [S1 D1].
    split; [exact S1|]. intros U. exact (D1 (D0 U)).
  - (* flatten *)
    destruct IH as [G0 G1]. destruct t0 as [| | | | |b K t1| | | | | | | |];
      try (destruct (G0 u Ec) as [s [Es Hs0]]; exists s; split; [exact Es|]; intros l Rl; exact (Hs0 l Rl)).
    simpl in G1. apply vbind_inl in Ec as [u1 [E1 Em]]. apply vbind_inl in Em as [ub [Eb Em]].
    destruct (G1 u1 E1) as [l' [El Hl']].
    destruct (fst (stands P D t1)) as [ls|] eqn:St; try discriminate. inversion El; subst ls.
    destruct (find_join P b K l') as [j|] eqn:Ej; [|discriminate].
    destruct (PhysicalKeys.key_is_common Hs K l' b) eqn:Kc; [|discriminate]. inversion Em; subst u.
    exists j. split; [simpl; rewrite St; simpl; exact Ej|].
    intros l [l0 [lb [R0 [Rb ->]]]].
    destruct (Hl' l0 R0) as [S0 D0]. destruct (build_sound C D Sg b ub lb I Eb Rb) as [Sb Db].
    destruct (flatten_sound j b K l' l0 lb _ Ej Kc S0 Sb eq_refl) as [S1 D1].
    split; [exact S1|]. intros U. apply andb_true_iff in U as [U1 U2]. exact (D1 (D0 U1) (Db U2)).
  - (* lookup *) discriminate.
  - (* tile *)
    destruct (proj1 IH u Ec) as [s [Es Hs0]]. exists s. split; [exact Es|].
    intros l [l0 [R0 Pm]]. destruct (Hs0 l0 R0) as [S0 D0].
    split; [exact (sup_eq_perm l l0 _ Pm S0)|]. intros U. exact (distinct_perm l l0 Pm (D0 U)).
  - (* partition *)
    destruct (proj1 IH u Ec) as [s [Es Hs0]]. exists s. split; [exact Es|].
    intros l [l0 [R0 Pm]]. destruct (Hs0 l0 R0) as [S0 D0].
    split; [exact (sup_eq_perm l l0 _ Pm S0)|]. intros U. exact (distinct_perm l l0 Pm (D0 U)).
  - (* fold *) discriminate.
  - (* group *)
    apply vbind_inl in Ec as [u0 [E0 Eg]].
    destruct (proj1 IH u0 E0) as [s [Es Hs0]].
    destruct (pop r) as [[| | | | | | | | | | |s' keys aggs]|] eqn:Er;
      destruct (fst (stands P D t0)) as [s1|] eqn:St; try discriminate. inversion Es; subst s1.
    destruct (u0 && String.eqb s s' && nodupb keys) eqn:Ok; [|discriminate]. inversion Eg; subst u.
    apply andb_true_iff in Ok as [Ok Nk]. apply andb_true_iff in Ok as [U0 Es']. apply String.eqb_eq in Es'. subst s'.
    apply nodupb_spec in Nk.
    exists r. split; [simpl; rewrite St; reflexivity|].
    intros l [l0 [R0 M]]. rewrite Er in M. destruct (Hs0 l0 R0) as [S0 D0]. specialize (D0 U0).
    rewrite (gstream_interp l0 keys aggs D0) in M.
    pose proof (group_interp_sound H h (fun x => In x l0) l0 keys aggs l (fun _ => iff_refl _) M) as G.
    assert (Ex : forall z, In z l <-> prel r z).
    { intros z. rewrite G, (group_den_sup l0 (prel s) keys aggs z S0), (prel_op r _ z Er). reflexivity. }
    split; [split; [intros z Hz; apply Ex; exact Hz|intros z Hz; exists z; split; [apply Ex; exact Hz|apply rs_refl]]|].
    intros _. rewrite <- (gstream_interp l0 keys aggs D0) in M. exact (gstream_distinct l0 keys aggs l Nk M).
  - (* canon *)
    apply vbind_inl in Ec as [u0 [E0 Ek]]. inversion Ek; subst u.
    destruct (proj1 IH u0 E0) as [s [Es Hs0]]. exists s. split; [exact Es|].
    intros l [l0 [R0 M]]. destruct (Hs0 l0 R0) as [S0 D0].
    destruct (executes P F D t0) eqn:Ex.
    + split; [exact (sup_eq_dedup l0 l _ S0 M)|]. intros _. exact (proj2 (proj2 M)).
    + rewrite orb_false_r. destruct M as [Pm|M].
      * split; [exact (sup_eq_perm l l0 _ Pm S0)|]. intros U. exact (distinct_perm l l0 Pm (D0 U)).
      * split; [exact (sup_eq_dedup l0 l _ S0 M)|]. intros _. exact (proj2 (proj2 M)).
  - (* store *)
    destruct (proj1 IH u Ec) as [s [Es Hs0]]. exists s. split; [exact Es|].
    intros l [l0 [R0 [El|[_ M]]]]; [subst l; exact (Hs0 l0 R0)|]. destruct (Hs0 l0 R0) as [S0 D0].
    split; [exact (sup_eq_dedup l0 l _ S0 M)|]. intros _. exact (proj2 (proj2 M)).
  - (* choose *)
    destruct arms as [|a rest]; [discriminate|].
    cbn [map] in Ec. destruct (fst (stands P D a)) as [s|] eqn:Esa; [|discriminate].
    destruct (all_same s (map (fun a => fst (stands P D a)) rest)) eqn:As; [|discriminate].
    assert (Arms : forall (X : sterm -> Prop) ts v, Forall (fun t => good C D Sg t /\ X t) ts ->
              (forall t, In t ts -> fst (stands P D t) = Some s) -> conj_res (map (chk C D) ts) = inl v ->
              forall t l, In t ts -> run H db P F h Sg D t l -> sup_eq l (prel s) /\ (v = true -> distinct l)).
    { intros X. induction ts as [|b ts IHts]; intros v Fa Ss Eg t l Ht Rl; [destruct Ht|].
      inversion Fa as [|? ? [Gb _] Fa']; subst. simpl in Eg.
      apply vbind_inl in Eg as [ub [Eb Eg]]. apply vbind_inl in Eg as [ur [Er' Eg]]. inversion Eg; subst v.
      destruct Ht as [<-|Ht].
      - destruct (Gb ub Eb) as [s' [Es' Hs']]. rewrite (Ss _ (or_introl eq_refl)) in Es'. inversion Es'; subst s'.
        destruct (Hs' l Rl) as [S1 D1]. split; [exact S1|]. intros U. apply andb_true_iff in U as [U _]. exact (D1 U).
      - destruct (IHts ur Fa' (fun t Ht => Ss t (or_intror Ht)) Er' t l Ht Rl) as [S1 D1].
        split; [exact S1|]. intros U. apply andb_true_iff in U as [_ U]. exact (D1 U). }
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
    destruct (Hin (a :: rest) Rl) as [t [Ht Rt]]. exact (Arms _ (a :: rest) u IH Ss Ec t l Ht Rt).
  - (* union *)
    apply vbind_inl in Ec as [ua [Ea Eu]].
    assert (Hsu : exists s, fst (stands P D (SUnion arms)) = Some s /\ u = false).
    { simpl in Eu |- *. destruct (find_union P _) as [s|]; [|discriminate]. inversion Eu. eauto. }
    destruct Hsu as [s [Esu ->]].
    assert (Arms : forall (X : sterm -> Prop) ts v, Forall (fun t => good C D Sg t /\ X t) ts ->
              conj_res (map (chk C D) ts) = inl v ->
              exists os, (fix go (l : list sterm) := match l with [] => [] | b :: l' => fst (stands P D b) :: go l' end) ts = map Some os /\
                forall ls, (fix all_run (ts : list sterm) : list row -> Prop :=
                              match ts with
                              | [] => fun l => l = []
                              | a :: rest => fun l => exists l1 l2, run H db P F h Sg D a l1 /\ all_run rest l2 /\ l = (l1 ++ l2)%list
                              end) ts ls ->
                  exists ss, Forall2 (fun a o => sup_eq a (prel o)) ss os /\ ls = List.concat ss).
    { intros X. induction ts as [|b ts IHts]; intros v Fa Eg.
      - exists []. split; [reflexivity|]. intros ls ->. exists []. split; [constructor|reflexivity].
      - inversion Fa as [|? ? [Gb _] Fa']; subst. simpl in Eg. apply vbind_inl in Eg as [ub [Eb Eg]].
        apply vbind_inl in Eg as [ur [Er' _]].
        destruct (Gb ub Eb) as [sb [Esb Hsb]]. destruct (IHts ur Fa' Er') as [os [Eos Hos]].
        exists (sb :: os). split; [simpl; rewrite Esb, Eos; reflexivity|].
        intros ls [l1 [l2 [R1 [R2 ->]]]]. destruct (Hos l2 R2) as [ss [F2 ->]].
        exists (l1 :: ss). split; [constructor; [exact (proj1 (Hsb l1 R1))|exact F2]|reflexivity]. }
    destruct (Arms _ arms ua IH Ea) as [os [Eos Hos]].
    exists s. split; [exact Esu|]. intros l Rl.
    destruct (Hos l Rl) as [ss [F2 ->]].
    simpl in Esu. rewrite Eos in Esu.
    split; [exact (union_sound s ss os _ Esu F2 eq_refl)|discriminate].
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
  - destruct (chk C D t) as [u|m] eqn:Ec; [|discriminate].
    apply (IH ((n, u) :: C) ((n, stands P D t) :: D) ((n, run H db P F h Sg D t) :: Sg)); [|exact E].
    destruct (proj1 (chk_sound Sets Wf C D Sg I t) u Ec) as [s [Es Hs0]].
    split; intros x; simpl; destruct (String.eqb x n) eqn:Exn.
    + intros u' Ex. inversion Ex; subst u'. exists s, (snd (stands P D t)), (run H db P F h Sg D t).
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

Lemma seq_check_sound Q : seq_check Q = None ->
  forall n R l, last_name Q = Some n -> assoc (fst (run_defs H db P F h [] [] (sq_defs Q))) n = Some R -> R l ->
  sup_eq l (prel (Physical.ph_output P)) /\
  (head_dedup P = false -> Physical.ph_consumer_canonical P = false ->
   distinct l /\ exists hs, assoc Hs (Physical.ph_output P) = Some hs /\ forall k, In k hs -> In k (Physical.ph_head P)).
Proof.
  unfold seq_check. intros E n R l Ln ER Rl.
  destruct (chk_defs [] [] (sq_defs Q)) as [[C D]|m] eqn:Ecd; [|discriminate].
  rewrite Ln in E.
  assert (I0 : inv [] [] []) by (split; intros x; simpl; [intros u Ex; inversion Ex|reflexivity]).
  destruct (chk_defs_sound (sq_defs Q) [] [] [] C D I0 Ecd) as [I ED].
  destruct (assoc C n) as [u|] eqn:Eu; [|discriminate].
  destruct (assoc D n) as [[[out|] f]|] eqn:Eo; try discriminate.
  destruct (proj1 I n u Eu) as [s [f' [R' [Ed [Es Hs0]]]]]. rewrite Eo in Ed. inversion Ed; subst s f'.
  rewrite ER in Es. inversion Es; subst R'. destruct (Hs0 l Rl) as [S0 D0].
  destruct (String.eqb out (Physical.ph_output P)) eqn:Eout; [|discriminate]. apply String.eqb_eq in Eout. subst out.
  split; [exact S0|]. intros Hd Cc. rewrite Hd, Cc in E. simpl in E.
  destruct u; [|discriminate]. destruct (assoc Hs (Physical.ph_output P)) as [hs|] eqn:Ehs; [|discriminate].
  destruct (forallb (fun k => mem k (Physical.ph_head P)) hs) eqn:Fa; [|discriminate].
  split; [exact (D0 eq_refl)|]. exists hs. split; [reflexivity|].
  intros k Hk. rewrite forallb_forall in Fa. apply mem_In. exact (Fa k Hk).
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
  destruct (seq_check_sound Hfvp db P F h Hs Sc Eh Sets Wf Q E n R l Ln ER Rl) as [[A B] U].
  unfold Physical.answers_den, RA.answers_den. cbn [Physical.erase RA.p_captures RA.p_decls RA.p_defs RA.p_output RA.p_head].
  destruct Out as [[-> ->]|[-> [us [Eus ->]]]].
  - split; [|intros _; constructor]. intros t. split; [intros []|]. intros [h' [Ec' _]]. congruence.
  - assert (Iu : forall t, In t us <-> Physical.answers_den H db P params t).
    { intros t. unfold Physical.answers_den, RA.answers_den.
      cbn [Physical.erase RA.p_captures RA.p_decls RA.p_defs RA.p_output RA.p_head]. split.
      - intros Ht. apply mapM_Forall2 in Eus. destruct (Forall2_in_r _ _ _ t Eus Ht) as [rho [Hr Er]].
        exists h. split; [exact Ecap|]. exists rho. split; [exact (A rho Hr)|exact Er].
      - intros [h' [Ec' [rho [Hr Er]]]]. rewrite Ecap in Ec'. inversion Ec'; subst h'.
        destruct (B rho Hr) as [rho' [Hr' Es]]. apply mapM_Forall2 in Eus.
        destruct (Forall2_in_l _ _ _ rho' Eus Hr') as [t' [Ht' Et']].
        rewrite (output_same h rho rho' _ Es) in Er. congruence. }
    destruct (head_dedup P) eqn:Hd.
    + split; [intros t; rewrite (dedup_In _ (tuple_eqb_sound H)); apply Iu|intros _; apply dedup_NoDup, tuple_eqb_iff].
    + split; [exact Iu|]. intros Cc. destruct (U eq_refl Cc) as [Dl [hs [Ehs Hk]]].
      apply (answers_nodup P h l us hs Dl); [|exact Hk|exact Eus].
      intros x Hx. exact (prel_hd db P h Hs Eh (Physical.ph_output P) hs x Ehs (A x Hx)).
Qed.

End Validate.
