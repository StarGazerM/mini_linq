(** * Lookup & Expand (Birler, Kemper, Neumann, PVLDB 17(11) 2024) versus
      semijoin / join.

    Model.
    - Relations are lists: bags.  Results are proved as list equality
      (same rows, same multiplicities, same order relative to the
      enumeration order of [M]) unless they say [Permutation] (same bag).
      A chained hash table enumerates a group in its own order, so only the
      bag content carries over to the paper's operator; SQL is bag-valued,
      so that is what matters.  Set semantics follows from bag semantics.
    - Inner Lookup/Expand use an arbitrary boolean join predicate
      [th : X -> Y -> bool] (equi-keys, composite keys and residuals are
      instances).  The produce-null theorem (Sec. 8) needs key equality:
      the paper's marker shortcut is unsound for residual predicates.
    - (A1) The paper's iterator (Sec. 3.2, "Expand uses the iterator from
      the input to iterate over all matches") is modelled by the exact match
      group it enumerates, as a re-iterable value:
          M th B x = filter (th x) B.
      [le_model.py] checks this against a chained hash table with pointer
      iterators.  Note: the paper's literal Fig. 3 pushdown pseudocode
      (code lines 16-27) never resets [iterator3] inside the outer
      do-while, so read literally it is wrong whenever the R2 group has
      more than one entry; A1 (and [.copy()] in le_model.py) is the
      reading its prose ("memory span") intends.
    - (A2) The fields that [th] reads and that [M] enumerates are immutable
      between Lookup and Expand.  Produce-null match markers are written
      during probing but are not part of [M].
*)

From Stdlib Require Import List Bool Permutation PeanoNat Lia.
Import ListNotations.

Set Implicit Arguments.

(* ------------------------------------------------------------------ *)
(** ** 1. Definitions *)

Section Defs.
  Variables X Y : Type.
  Variable th : X -> Y -> bool.

  (** Exact match group: what a Lookup's iterator enumerates (A1). *)
  Definition M (B : list Y) (x : X) : list Y := filter (th x) B.

  (** Paper Sec. 3.2 [lookup_consume]: find; if done, drop; else emit
      (tuple, iterator). *)
  Definition lookup (B : list Y) (L : list X) : list (X * list Y) :=
    flat_map (fun x => match M B x with
                       | [] => []
                       | m => [(x, m)]
                       end) L.

  (** Paper Sec. 3.2 [expand_consume]: walk the carried iterator. *)
  Definition expand (P : list (X * list Y)) : list (X * Y) :=
    flat_map (fun p => map (pair (fst p)) (snd p)) P.

  (** Relational algebra. *)
  Definition semijoin (B : list Y) (L : list X) : list X :=
    filter (fun x => existsb (th x) B) L.

  Definition antijoin (B : list Y) (L : list X) : list X :=
    filter (fun x => negb (existsb (th x) B)) L.

  Definition join (B : list Y) (L : list X) : list (X * Y) :=
    flat_map (fun x => map (pair x) (M B x)) L.

  (** "Pipelined semijoin that memoizes its probe": for each surviving
      tuple, pair it with the probe result.  No iterator object exists. *)
  Definition memo_semijoin (B : list Y) (L : list X) : list (X * list Y) :=
    map (fun x => (x, M B x)) (semijoin B L).

  (** Iterator invariant: every carried iterator is exactly the re-probe
      of its own visible tuple. *)
  Definition Inv (B : list Y) (P : list (X * list Y)) : Prop :=
    Forall (fun p => snd p = M B (fst p)) P.
End Defs.

Arguments M {X Y} th B x.
Arguments lookup {X Y} th B L.
Arguments expand {X Y} P.
Arguments semijoin {X Y} th B L.
Arguments antijoin {X Y} th B L.
Arguments join {X Y} th B L.
Arguments memo_semijoin {X Y} th B L.
Arguments Inv {X Y} th B P.

(* ------------------------------------------------------------------ *)
(** ** 2. Basic lemmas *)

Lemma existsb_false_filter_nil {A} (f : A -> bool) l :
  existsb f l = false <-> filter f l = [].
Proof.
  induction l as [|a l IH]; simpl; [tauto|].
  destruct (f a); simpl; [split; discriminate|exact IH].
Qed.

Lemma existsb_filter_nil {A} (f : A -> bool) l :
  existsb f l = match filter f l with [] => false | _ => true end.
Proof.
  destruct (filter f l) eqn:E.
  - apply existsb_false_filter_nil; exact E.
  - destruct (existsb f l) eqn:E2; [reflexivity|].
    apply existsb_false_filter_nil in E2. congruence.
Qed.

(** Key lemma: dropping a tuple whose match group is empty is invisible to
    any consumer that produces nothing from an empty group. *)
Lemma drop_irrelevant {X Y Z} (th : X -> Y -> bool) B L
      (g : X * list Y -> list Z) :
  (forall x, g (x, []) = []) ->
  flat_map g (lookup th B L) = flat_map (fun x => g (x, M th B x)) L.
Proof.
  intros Hg. unfold lookup.
  induction L as [|x L IH]; simpl; [reflexivity|].
  rewrite flat_map_app, IH.
  destruct (M th B x) eqn:E; simpl.
  - rewrite Hg. reflexivity.
  - rewrite app_nil_r. reflexivity.
Qed.

Lemma flat_map_ext_eq {A B} (f g : A -> list B) l :
  (forall a, f a = g a) -> flat_map f l = flat_map g l.
Proof. intros H. induction l; simpl; [reflexivity|]. rewrite H, IHl. reflexivity. Qed.

Lemma flat_map_flat_map {A B C} (f : B -> list C) (g : A -> list B) l :
  flat_map f (flat_map g l) = flat_map (fun a => flat_map f (g a)) l.
Proof. induction l; simpl; [reflexivity|]. rewrite flat_map_app, IHl. reflexivity. Qed.

Lemma flat_map_map {A B C} (f : B -> list C) (h : A -> B) l :
  flat_map f (map h l) = flat_map (fun a => f (h a)) l.
Proof. induction l; simpl; [reflexivity|]. rewrite IHl. reflexivity. Qed.

Lemma perm_of_eq {A} (l l' : list A) : l = l' -> Permutation l l'.
Proof. intros ->. apply Permutation_refl. Qed.

Lemma flat_map_nil {A B} (f : A -> list B) l :
  (forall a, f a = []) -> flat_map f l = [].
Proof. intros H. induction l; simpl; [reflexivity|]. rewrite H, IHl. reflexivity. Qed.
(** A selection on the visible tuple commutes with Lookup. *)
Lemma filter_lookup {X Y} (th : X -> Y -> bool) (q : X -> bool) B L :
  filter (fun p => q (fst p)) (lookup th B L) = lookup th B (filter q L).
Proof.
  unfold lookup. induction L as [|x L IH]; simpl; [reflexivity|].
  rewrite filter_app, IH.
  destruct (M th B x) eqn:E; simpl; destruct (q x) eqn:Q; simpl;
    rewrite ?E; reflexivity.
Qed.

(* ------------------------------------------------------------------ *)
(** ** 3. Core theorems: one Lookup and its Expand *)

(** T1. The visible part of a Lookup is exactly the semijoin. *)
Theorem head_lookup {X Y} (th : X -> Y -> bool) B L :
  map fst (lookup th B L) = semijoin th B L.
Proof.
  induction L as [|x L IH]; [reflexivity|].
  unfold lookup, semijoin in *; simpl.
  rewrite (existsb_filter_nil (th x) B); fold (M th B x).
  destruct (M th B x); simpl; rewrite IH; reflexivity.
Qed.

(** T2. Expand after Lookup is exactly the join. *)
Theorem expand_lookup {X Y} (th : X -> Y -> bool) B L :
  expand (lookup th B L) = join th B L.
Proof.
  unfold expand, join.
  rewrite (drop_irrelevant th B L (fun p => map (pair (fst p)) (snd p))).
  - reflexivity.
  - reflexivity.
Qed.

(** T3. Lookup *is* a pipelined semijoin that memoizes its probe: the
    carried iterator is a function of (B, x).  Qualifier: of x's columns
    that [th] reads.  If a projection drops those columns before Expand,
    the iterator is the only carrier of the match group (see
    [projection_iterator_not_reprobe]); an RA lowering must then keep the
    key columns until the rejoin. *)
Theorem lookup_is_memo_semijoin {X Y} (th : X -> Y -> bool) B L :
  lookup th B L = memo_semijoin th B L.
Proof.
  induction L as [|x L IH]; [reflexivity|].
  unfold lookup, memo_semijoin, semijoin in *; simpl.
  rewrite (existsb_filter_nil (th x) B); fold (M th B x).
  destruct (M th B x) eqn:E; simpl; rewrite IH; [reflexivity|].
  rewrite E. reflexivity.
Qed.

(** T4. Join decomposes as semijoin-then-join (the "semijoin + rejoin"
    lowering computes the same bag, in the same order). *)
Theorem join_after_semijoin {X Y} (th : X -> Y -> bool) B L :
  join th B (semijoin th B L) = join th B L.
Proof.
  induction L as [|x L IH]; [reflexivity|].
  unfold join, semijoin in *; simpl.
  rewrite (existsb_filter_nil (th x) B); fold (M th B x).
  destruct (M th B x) eqn:E; simpl; rewrite IH; [|rewrite E]; reflexivity.
Qed.

Corollary expand_lookup_eq_semijoin_rejoin {X Y} (th : X -> Y -> bool) B L :
  expand (lookup th B L) = join th B (semijoin th B L).
Proof. rewrite expand_lookup, join_after_semijoin. reflexivity. Qed.

(** The iterator's information content is exactly the probe key. *)
Theorem iterator_is_key {X Y K} (k : X -> K) (tk : K -> Y -> bool) B x x' :
  k x = k x' ->
  M (fun x y => tk (k x) y) B x = M (fun x y => tk (k x) y) B x'.
Proof. intros H. unfold M. rewrite H. reflexivity. Qed.

(** ... and once the key is projected away, no re-probe recovers it. *)
Example projection_iterator_not_reprobe :
  let th := fun (x : nat * nat) (y : nat) => Nat.eqb (fst x) y in
  let L := [(1,0);(2,0)] in let B := [1;2] in
  expand (map (fun p => (snd (fst p), snd p)) (lookup th B L)) = [(0,1);(0,2)]
  /\ map snd (semijoin th B L) = [0;0]
  /\ forall th' : nat -> nat -> bool, join th' B [0;0] <> [(0,1);(0,2)].
Proof.
  split; [reflexivity|split; [reflexivity|]].
  intros th'. unfold join, M; simpl.
  destruct (th' 0 1), (th' 0 2); simpl; discriminate.
Qed.

(* ------------------------------------------------------------------ *)
(** ** 4. Deferred expansion: iterators survive arbitrary row-preserving
       operators (filters, further lookups, reorderings) *)

Lemma lookup_Inv {X Y} (th : X -> Y -> bool) B L : Inv th B (lookup th B L).
Proof.
  unfold Inv. induction L as [|x L IH]; simpl; [constructor|].
  unfold lookup in *; simpl.
  destruct (M th B x) eqn:E; simpl; [exact IH|].
  constructor; [simpl; symmetry; exact E|exact IH].
Qed.

(** Any operator whose output rows are rows of its input preserves the
    invariant (selections on visible columns, semijoins, reorderings,
    duplicate elimination of whole rows).  Projections are NOT covered. *)
Lemma Inv_incl {X Y} (th : X -> Y -> bool) B P P' :
  Inv th B P -> (forall p, In p P' -> In p P) -> Inv th B P'.
Proof.
  unfold Inv. intros H Hin. apply Forall_forall. intros p Hp.
  rewrite Forall_forall in H. apply H, Hin, Hp.
Qed.

(** T5. Expanding a carried iterator equals re-probing the build with the
    visible tuple, for ANY stream satisfying the invariant. *)
Theorem expand_Inv {X Y} (th : X -> Y -> bool) B P :
  Inv th B P -> expand P = join th B (map fst P).
Proof.
  unfold Inv, expand, join. induction P as [|[x m] P IH]; intros H;
    simpl; [reflexivity|].
  inversion H as [|? ? Hx HP]; subst. simpl in Hx. subst m.
  rewrite IH by exact HP. reflexivity.
Qed.

(** T5'. Weak form: after any row-preserving [f], expanding = re-probing
    the visible tuples that [f] kept. *)
Theorem deferred_expand {X Y} (th : X -> Y -> bool) B L
      (f : list (X * list Y) -> list (X * list Y)) :
  (forall P p, In p (f P) -> In p P) ->
  expand (f (lookup th B L)) = join th B (map fst (f (lookup th B L))).
Proof.
  intros Hf. apply expand_Inv.
  apply Inv_incl with (P := lookup th B L); [apply lookup_Inv|apply Hf].
Qed.

(** T5''. Strong form: if [f] acts on memoized rows as some [g] acts on
    the visible tuples, then  Lookup; f; Expand  =  semijoin; g; join. *)
Theorem deferred_expand_nat {X Y} (th : X -> Y -> bool) B L
  (f : list (X * list Y) -> list (X * list Y)) (g : list X -> list X) :
  (forall xs, f (map (fun x => (x, M th B x)) xs)
              = map (fun x => (x, M th B x)) (g xs)) ->
  expand (f (lookup th B L)) = join th B (g (semijoin th B L)).
Proof.
  intros Hf. rewrite lookup_is_memo_semijoin. unfold memo_semijoin.
  rewrite Hf. unfold expand, join.
  induction (g (semijoin th B L)); simpl; congruence.
Qed.

(** SIP (Sec. 4.1): an over-approximating prefilter (Bloom filter: no false
    negatives) placed directly before the exact Lookup into the same build
    is invisible.  Scope: moving an earlier filter up to that Lookup needs
    commutation (through selections and inner Lookups: [filter_lookup]);
    across a null-producing operator it is NOT neutral, see
    [bloom_breaks_every_rejoin]. *)
Theorem sip_neutral {X Y} (th : X -> Y -> bool) (f : X -> bool) B L :
  (forall x, existsb (th x) B = true -> f x = true) ->
  lookup th B (filter f L) = lookup th B L.
Proof.
  intros H. unfold lookup. induction L as [|x L IH]; simpl; [reflexivity|].
  destruct (f x) eqn:F; simpl; rewrite IH; [reflexivity|].
  destruct (existsb (th x) B) eqn:E.
  - rewrite (H x E) in F. discriminate.
  - apply existsb_false_filter_nil in E. fold (M th B x) in E. rewrite E.
    reflexivity.
Qed.

(** Concrete instance: a selection on the visible tuple between Lookup and
    Expand commutes with the semijoin. *)
Theorem filter_between {X Y} (th : X -> Y -> bool) (q : X -> bool) B L :
  expand (filter (fun p => q (fst p)) (lookup th B L))
  = join th B (filter q (semijoin th B L)).
Proof.
  rewrite (expand_Inv (th:=th) (B:=B)).
  - f_equal. rewrite <- head_lookup.
    induction (lookup th B L) as [|[x m] P IH]; simpl; [reflexivity|].
    destruct (q x); simpl; rewrite IH; reflexivity.
  - apply Inv_incl with (P := lookup th B L); [apply lookup_Inv|].
    intros p Hp. apply filter_In in Hp. tauto.
Qed.

(* ------------------------------------------------------------------ *)
(** ** 5. Eq. (8): sibling Lookups reorder = semijoins commute *)

Theorem eq8_sibling_reorder {X Y Z} (t1 : X -> Y -> bool) (t2 : X -> Z -> bool)
        (B : list Y) (C : list Z) (L : list X) :
  map (fun q => (fst (fst q), snd (fst q), snd q))
      (lookup (fun p => t2 (fst p)) C (lookup t1 B L))
  = map (fun q => (fst (fst q), snd q, snd (fst q)))
      (lookup (fun p => t1 (fst p)) B (lookup t2 C L)).
Proof.
  induction L as [|x L IH]; [reflexivity|].
  unfold lookup, M in *; simpl.
  destruct (filter (t1 x) B) eqn:E1; destruct (filter (t2 x) C) eqn:E2;
    simpl; rewrite ?E1, ?E2; simpl; try rewrite IH; try reflexivity;
    rewrite ?E1, ?E2; simpl; rewrite IH; reflexivity.
Qed.

Theorem semijoin_commute {X Y Z} (t1 : X -> Y -> bool) (t2 : X -> Z -> bool)
        (B : list Y) (C : list Z) (L : list X) :
  semijoin t2 C (semijoin t1 B L) = semijoin t1 B (semijoin t2 C L).
Proof.
  unfold semijoin. induction L as [|x L IH]; [reflexivity|]; simpl.
  destruct (existsb (t1 x) B) eqn:E1; destruct (existsb (t2 x) C) eqn:E2;
    simpl; rewrite ?E1, ?E2; simpl; rewrite ?IH; reflexivity.
Qed.

(** Fig. 3: two sibling Lookups from R1, then both Expands, is the
    three-way join. *)
Section Fig3.
  Variables X Y Z : Type.
  Variable t12 : X -> Y -> bool.
  Variable t13 : X -> Z -> bool.
  Variables (R1 : list X) (R2 : list Y) (R3 : list Z).

  Definition estar_sib (P : list (X * list Y * list Z)) : list (X * Y * Z) :=
    flat_map (fun q => let '(x, mY, mZ) := q in
                flat_map (fun y => map (fun z => (x, y, z)) mZ) mY) P.

  Theorem fig3_estar :
    estar_sib (lookup (fun p => t13 (fst p)) R3 (lookup t12 R2 R1))
    = flat_map (fun xy => map (fun z => (fst xy, snd xy, z)) (M t13 R3 (fst xy)))
               (join t12 R2 R1).
  Proof.
    unfold estar_sib.
    rewrite (drop_irrelevant (fun p => t13 (fst p)) R3 (lookup t12 R2 R1)
      (fun q => let '(x, mY, mZ) := q in
                flat_map (fun y => map (fun z => (x, y, z)) mZ) mY)).
    2:{ intros [x mY]. apply flat_map_nil. reflexivity. }
    rewrite (drop_irrelevant t12 R2 R1
      (fun p => let '(x, mY, mZ) := (p, M (fun p0 => t13 (fst p0)) R3 p) in
                flat_map (fun y => map (fun z => (x, y, z)) mZ) mY)) by reflexivity.
    unfold join. rewrite flat_map_flat_map. apply flat_map_ext_eq. intros x.
    rewrite flat_map_map. reflexivity.
  Qed.
End Fig3.

Lemma lookup_app {A B} (th : A -> B -> bool) C l1 l2 :
  lookup th C (l1 ++ l2) = lookup th C l1 ++ lookup th C l2.
Proof. unfold lookup. apply flat_map_app. Qed.

(** Eq. (5): expanding the inner head R2 of (R1 -> (R2 -> S2)) -> S3
    gives ((R1 ∪ R2) -> S2) -> S3, where R1 ∪ R2 denotes R1 ⋈ R2. *)
Section Eq5.
  Variables X Y Z2 Z3 : Type.
  Variable t12 : X -> Y -> bool.
  Variable t2 : Y -> Z2 -> bool.
  Variable t3 : X -> Z3 -> bool.
  Variables (R1 : list X) (R2 : list Y) (C2 : list Z2) (C3 : list Z3).

  Definition B2 := lookup t2 C2 R2.
  Definition lhs_state :=
    lookup (fun q : X * list (Y * list Z2) => t3 (fst q)) C3
           (lookup (fun x (p : Y * list Z2) => t12 x (fst p)) B2 R1).
  Definition e_R2 (P : list (X * list (Y * list Z2) * list Z3)) :=
    flat_map (fun q => let '(x, m2, m3) := q in
                map (fun yz => ((x, fst yz), snd yz, m3)) m2) P.
  Definition rhs_state :=
    lookup (fun q : X * Y * list Z2 => t3 (fst (fst q))) C3
           (lookup (fun xy : X * Y => t2 (snd xy)) C2 (join t12 R2 R1)).

  Lemma lookup_pair x ys :
    lookup (fun xy : X * Y => t2 (snd xy)) C2 (map (pair x) ys)
    = map (fun p => ((x, fst p), snd p)) (lookup t2 C2 ys).
  Proof.
    induction ys as [|y ys IH]; [reflexivity|]. unfold lookup in *; simpl.
    unfold M at 1 3; simpl. destruct (filter (t2 y) C2); simpl; rewrite IH; reflexivity.
  Qed.

  Lemma lookup_const {A} (pr : A -> X) x (l : list A) :
    (forall p, In p l -> pr p = x) ->
    lookup (fun q => t3 (pr q)) C3 l
    = match M t3 C3 x with [] => [] | m => map (fun p => (p, m)) l end.
  Proof.
    intros H. induction l as [|p l IH]; simpl.
    - destruct (M t3 C3 x); reflexivity.
    - unfold lookup in *; simpl. rewrite IH by (intros; apply H; right; assumption).
      assert (pr p = x) by (apply H; left; reflexivity). subst x.
      unfold M at 1; simpl. fold (M t3 C3 (pr p)). destruct (M t3 C3 (pr p)); reflexivity.
  Qed.

  Theorem eq5 : e_R2 lhs_state = rhs_state.
  Proof.
    unfold e_R2, lhs_state, rhs_state.
    induction R1 as [|x L IH]; [reflexivity|].
    change (join t12 R2 (x :: L)) with (map (pair x) (M t12 R2 x) ++ join t12 R2 L).
    rewrite !lookup_app, <- IH. clear IH.
    change (x :: L) with ([x] ++ L). rewrite !lookup_app, flat_map_app. f_equal.
    rewrite lookup_pair.
    assert (Hm2 : M (fun x p => t12 x (fst p)) B2 x = lookup t2 C2 (M t12 R2 x)).
    { unfold M, B2. apply filter_lookup. }
    rewrite (@lookup_const _ (fun q => fst q) x).
    all: try (intros p Hp; unfold lookup in Hp; simpl in Hp;
              destruct (M _ B2 x); simpl in Hp; [contradiction|];
              destruct Hp as [<-|[]]; reflexivity).
    rewrite (@lookup_const _ (fun q => fst (fst q)) x).
    2:{ intros p Hp. apply in_map_iff in Hp as [q [<- _]]. reflexivity. }
    unfold lookup at 1; simpl. rewrite Hm2.
    destruct (lookup t2 C2 (M t12 R2 x)) as [|q m2] eqn:E2.
    - destruct (M t3 C3 x); reflexivity.
    - destruct (M t3 C3 x) as [|z m3]; simpl; [reflexivity|].
      rewrite !app_nil_r. f_equal. rewrite map_map. reflexivity.
  Qed.
End Eq5.

(* ------------------------------------------------------------------ *)
(** ** 6. Fig. 4: a build side that is itself an L&E expression
       (iterators stored inside a hash table, Expand pulled up through
       the build) *)

Section Nested.
  Variables X Y Z : Type.
  Variable t12 : X -> Y -> bool.
  Variable t23 : Y -> Z -> bool.
  Variables (R1 : list X) (R2 : list Y) (R3 : list Z).

  (** Build on R2 whose records carry iterators into R3: [R2 -> R3]. *)
  Definition B23 : list (Y * list Z) := lookup t23 R3 R2.

  (** Probe it with R1: [R1 -> (R2 -> R3)]. *)
  Definition P123 : list (X * list (Y * list Z)) :=
    lookup (fun x p => t12 x (fst p)) B23 R1.

  (** e*: expand everything. *)
  Definition estar (P : list (X * list (Y * list Z))) : list (X * Y * Z) :=
    flat_map (fun p => flat_map (fun q => map (fun z => (fst p, fst q, z))
                                              (snd q)) (snd p)) P.

  (** Left-deep RA: (R1 join R2) join R3. *)
  Definition join123 : list (X * Y * Z) :=
    flat_map (fun xy => map (fun z => (fst xy, snd xy, z)) (M t23 R3 (snd xy)))
             (join t12 R2 R1).

  Lemma inner_drop x :
    flat_map (fun q => map (fun z => (x, fst q, z)) (snd q))
             (filter (fun p => t12 x (fst p)) B23)
    = flat_map (fun y => map (fun z => (x, y, z)) (M t23 R3 y))
               (filter (t12 x) R2).
  Proof.
    unfold B23. rewrite filter_lookup.
    rewrite (drop_irrelevant t23 R3 (filter (t12 x) R2)
               (fun q => map (fun z => (x, fst q, z)) (snd q))) by reflexivity.
    reflexivity.
  Qed.

  (** T6. Fig. 4 computes the ordinary three-way join. *)
  Theorem fig4_estar : estar P123 = join123.
  Proof.
    unfold estar, P123, join123.
    rewrite (drop_irrelevant (fun x p => t12 x (fst p)) B23 R1
               (fun p => flat_map (fun q => map (fun z => (fst p, fst q, z))
                                                 (snd q)) (snd p)))
      by reflexivity.
    unfold join. rewrite flat_map_flat_map.
    apply flat_map_ext_eq. intros x. simpl.
    rewrite flat_map_map. simpl.
    exact (inner_drop x).
  Qed.

  (** T7. Its visible part is the nested semijoin  R1 ⋉ (R2 ⋉ R3). *)
  Theorem fig4_head :
    map fst P123 = semijoin t12 (semijoin t23 R3 R2) R1.
  Proof.
    unfold P123. rewrite head_lookup. unfold semijoin at 1 2.
    apply filter_ext. intros x.
    rewrite <- (head_lookup t23 R3 R2). fold B23.
    induction B23 as [|[y m] B IH]; simpl; [reflexivity|].
    rewrite IH. reflexivity.
  Qed.

  (** T8. No dangling tuples (two-phase on the chain): every surviving R1
      row has at least one complete answer. *)
  Theorem fig4_no_dangling p :
    In p P123 -> estar [p] <> [].
  Proof.
    intros Hp.
    assert (Hi := lookup_Inv (fun x p => t12 x (fst p)) B23 R1).
    unfold Inv in Hi; rewrite Forall_forall in Hi.
    destruct p as [x ms].
    assert (Hne : ms <> []).
    { unfold P123, lookup in Hp. apply in_flat_map in Hp.
      destruct Hp as [x' [_ Hx']].
      destruct (M _ B23 x'); simpl in Hx'; [contradiction|].
      destruct Hx' as [Heq|[]]; inversion Heq; discriminate. }
    destruct ms as [|[y ns] ms']; [contradiction|].
    assert (Hin : In (y, ns) B23).
    { specialize (Hi _ Hp); simpl in Hi.
      assert (In (y, ns) (M (fun x p => t12 x (fst p)) B23 x))
        by (rewrite <- Hi; left; reflexivity).
      unfold M in H. apply filter_In in H. tauto. }
    assert (Hns : ns <> []).
    { unfold B23, lookup in Hin. apply in_flat_map in Hin.
      destruct Hin as [y' [_ Hy']].
      destruct (M t23 R3 y'); simpl in Hy'; [contradiction|].
      destruct Hy' as [Heq|[]]; inversion Heq; discriminate. }
    destruct ns as [|z ns']; [contradiction|].
    unfold estar; simpl. discriminate.
  Qed.
End Nested.

(** T8'. Every iterator reachable from a surviving root row is nonempty:
    every partial expansion extends (two-phase, §3.4). *)
Theorem fig4_inner_nonempty {X Y Z} (t12 : X -> Y -> bool)
        (t23 : Y -> Z -> bool) R1 R2 R3 p q :
  In p (P123 t12 t23 R1 R2 R3) -> In q (snd p) -> snd q <> [].
Proof.
  intros Hp Hq.
  pose proof (lookup_Inv (fun x p => t12 x (fst p)) (B23 t23 R2 R3) R1) as Hi.
  unfold Inv in Hi; rewrite Forall_forall in Hi. specialize (Hi _ Hp).
  rewrite Hi in Hq. unfold M in Hq. apply filter_In in Hq as [Hq _].
  unfold B23, lookup in Hq. apply in_flat_map in Hq as [y [_ Hy]].
  destruct (M t23 R3 y) eqn:E; simpl in Hy; [contradiction|].
  destruct Hy as [<-|[]]; simpl; discriminate.
Qed.

(* ------------------------------------------------------------------ *)
(** ** 7. Expand3 (Sec. 3.5.3) on the triangle R(a,b), S(b,c), T(c,a) *)

Lemma flat_map_app_distr {A B} (g h : A -> list B) l :
  Permutation (flat_map (fun a => g a ++ h a) l)
              (flat_map g l ++ flat_map h l).
Proof.
  induction l as [|a l IH]; simpl; [constructor|].
  rewrite <- !app_assoc. apply Permutation_app_head.
  eapply Permutation_trans; [apply Permutation_app_head, IH|].
  rewrite !app_assoc. apply Permutation_app_tail, Permutation_app_comm.
Qed.

Lemma flat_map_swap {A B C} (f : A -> B -> list C) (xs : list A) (ys : list B) :
  Permutation (flat_map (fun x => flat_map (fun y => f x y) ys) xs)
              (flat_map (fun y => flat_map (fun x => f x y) xs) ys).
Proof.
  induction xs as [|x xs IH]; simpl.
  - induction ys; simpl; [constructor|assumption].
  - eapply Permutation_trans; [apply Permutation_app_head, IH|].
    apply Permutation_sym, flat_map_app_distr.
Qed.

Lemma flat_map_ext_perm {A B} (f g : A -> list B) l :
  (forall a, Permutation (f a) (g a)) ->
  Permutation (flat_map f l) (flat_map g l).
Proof.
  intros H. induction l; simpl; [constructor|].
  apply Permutation_app; auto.
Qed.

Lemma flat_map_filter {A B} (p : A -> bool) (f : A -> list B) l :
  flat_map f (filter p l) = flat_map (fun a => if p a then f a else []) l.
Proof.
  induction l as [|a l IH]; simpl; [reflexivity|].
  destruct (p a); simpl; rewrite IH; reflexivity.
Qed.

Section Expand3.
  Variables R S T : Type.
  Variable rs : R -> S -> bool.  (* R.b = S.b : primary lookup into S *)
  Variable rt : R -> T -> bool.  (* R.a = T.a : primary lookup into T *)
  Variable st : S -> T -> bool.  (* S.c = T.c : residual, checked by Expand3 *)
  Variables (Rr : list R) (Ss : list S) (Ts : list T).

  (** Both primary lookups: (R -> S) -> T.  Neither checks S.c = T.c. *)
  Definition lookups2 : list (R * list S * list T) :=
    lookup (fun p => rt (fst p)) Ts (lookup rs Ss Rr).

  (** Expand3 branch "iterate S-group, probe secondary T[a,c]". *)
  Definition e3_S (r : R) (mS : list S) (_ : list T) : list (R * S * T) :=
    flat_map (fun s => map (fun t => (r, s, t))
                           (filter (fun t => rt r t && st s t) Ts)) mS.

  (** Expand3 branch "iterate T-group, probe secondary S[b,c]". *)
  Definition e3_T (r : R) (_ : list S) (mT : list T) : list (R * S * T) :=
    flat_map (fun t => map (fun s => (r, s, t))
                           (filter (fun s => rs r s && st s t) Ss)) mT.

  (** The paper's Expand3: pick the smaller group. *)
  Definition e3 (q : R * list S * list T) : list (R * S * T) :=
    let '(r, mS, mT) := q in
    if length mS <? length mT then e3_S r mS mT else e3_T r mS mT.

  (** Specification: the triangle join. *)
  Definition triangle : list (R * S * T) :=
    flat_map (fun r => flat_map (fun s =>
      flat_map (fun t => if rt r t && st s t then [(r, s, t)] else []) Ts)
      (filter (rs r) Ss)) Rr.

  Lemma map_filter_as_flat_map {A B} (p : A -> bool) (g : A -> B) l :
    map g (filter p l) = flat_map (fun a => if p a then [g a] else []) l.
  Proof.
    induction l as [|a l IH]; simpl; [reflexivity|].
    destruct (p a); simpl; rewrite IH; reflexivity.
  Qed.

  Lemma e3_S_spec r mT :
    e3_S r (M rs Ss r) mT
    = flat_map (fun s => flat_map (fun t =>
        if rt r t && st s t then [(r, s, t)] else []) Ts) (filter (rs r) Ss).
  Proof.
    unfold e3_S, M. induction (filter (rs r) Ss) as [|s l IH]; simpl;
      [reflexivity|].
    rewrite IH, map_filter_as_flat_map. reflexivity.
  Qed.

  Lemma e3_T_spec r mS :
    Permutation
      (e3_T r mS (M rt Ts r))
      (flat_map (fun s => flat_map (fun t =>
         if rt r t && st s t then [(r, s, t)] else []) Ts) (filter (rs r) Ss)).
  Proof.
    unfold e3_T, M.
    set (f := fun s t => if rs r s && rt r t && st s t then [(r, s, t)] else []).
    transitivity (flat_map (fun t => flat_map (fun s => f s t) Ss) Ts).
    { apply perm_of_eq. rewrite flat_map_filter.
      apply flat_map_ext_eq. intros t. unfold f.
      destruct (rt r t); simpl.
      - rewrite map_filter_as_flat_map. apply flat_map_ext_eq. intros s.
        destruct (rs r s); reflexivity.
      - symmetry. apply flat_map_nil. intros s. destruct (rs r s); reflexivity. }
    transitivity (flat_map (fun s => flat_map (fun t => f s t) Ts) Ss).
    { exact (flat_map_swap (fun t s => f s t) Ts Ss). }
    apply perm_of_eq. rewrite flat_map_filter.
    apply flat_map_ext_eq. intros s. unfold f.
    destruct (rs r s); simpl.
    - apply flat_map_ext_eq. intros t. reflexivity.
    - apply flat_map_nil. intros t. reflexivity.
  Qed.

  (** T9. Expand3 after the two primary lookups is the triangle join (as a
      bag), whichever branch the length test picks. *)
  Theorem expand3_correct :
    Permutation (flat_map e3 lookups2) triangle.
  Proof.
    unfold lookups2, triangle.
    rewrite (drop_irrelevant (fun p => rt (fst p)) Ts (lookup rs Ss Rr) e3)
      by (intros [r mS]; destruct mS; reflexivity).
    rewrite (drop_irrelevant rs Ss Rr
               (fun p => e3 (p, M (fun p0 => rt (fst p0)) Ts p))).
    2:{ intros r. simpl. destruct (M (fun p0 : R * list S => rt (fst p0)) Ts (r, []));
        reflexivity. }
    apply flat_map_ext_perm. intros r. simpl.
    change (M (fun p0 : R * list S => rt (fst p0)) Ts (r, M rs Ss r))
      with (M rt Ts r).
    destruct (length (M rs Ss r) <? length (M rt Ts r)).
    - rewrite e3_S_spec. apply Permutation_refl.
    - apply e3_T_spec.
  Qed.
End Expand3.

(** T10. On a cycle the Lookup (= semijoin) phase alone is NOT a full
    reducer: the paper's triangle with R={(1,2)}, S={(2,3)}, T={(4,1)}.
    Rows are (a,b), (b,c), (c,a). *)
Example cycle_lookups_survive_but_answer_empty :
  let rs := fun (r s : nat * nat) => Nat.eqb (snd r) (fst s) in
  let rt := fun (r t : nat * nat) => Nat.eqb (fst r) (snd t) in
  let st := fun (s t : nat * nat) => Nat.eqb (snd s) (fst t) in
  lookups2 rs rt [(1,2)] [(2,3)] [(4,1)] = [((1,2), [(2,3)], [(4,1)])]
  /\ triangle rs rt st [(1,2)] [(2,3)] [(4,1)] = [].
Proof. split; reflexivity. Qed.

(* ------------------------------------------------------------------ *)
(** ** 8. Outer modes (Sec. 3.7) *)

Section Outer.
  Variables X Y : Type.
  Variable th : X -> Y -> bool.

  (** produce-all Lookup: keep every left tuple; an empty group is the
      NULL iterator. *)
  Definition lookupA (B : list Y) (L : list X) : list (X * list Y) :=
    map (fun x => (x, M th B x)) L.

  Definition expandA (P : list (X * list Y)) : list (X * option Y) :=
    flat_map (fun p => match snd p with
                       | [] => [(fst p, None)]
                       | m => map (fun y => (fst p, Some y)) m
                       end) P.

  (** T11a. A produce-all Lookup's visible part is the whole input, NOT a
      semijoin: it is a "mark" (left-outer) probe. *)
  Theorem headA B L : map fst (lookupA B L) = L.
  Proof. unfold lookupA. rewrite map_map. apply map_id. Qed.

  (** T11b. Its Expand is the left outer join = (L ⋈ B) ⊎ pad(L ▷ B). *)
  Theorem expandA_left_outer B L :
    Permutation (expandA (lookupA B L))
      (map (fun p => (fst p, Some (snd p))) (join th B L)
       ++ map (fun x => (x, None)) (antijoin th B L)).
  Proof.
    unfold expandA, lookupA, join, antijoin.
    induction L as [|x L IH]; simpl; [constructor|].
    rewrite map_app.
    rewrite (existsb_filter_nil (th x) B). fold (M th B x).
    destruct (M th B x) as [|y m] eqn:E; simpl.
    - apply Permutation_cons_app. exact IH.
    - apply perm_skip. rewrite map_map. simpl.
      rewrite <- app_assoc. apply Permutation_app_head. exact IH.
  Qed.

  (** produce-null, variant without the paper's shortcut: every hit marks
      its whole group.  Correct for any predicate. *)
  Fixpoint marks (L : list X) (B : list Y) : list bool :=
    match L with
    | [] => map (fun _ => false) B
    | x :: L' => map (fun p => fst p || snd p)
                     (combine (map (th x) B) (marks L' B))
    end.

  Definition null_rows (L : list X) (B : list Y) : list Y :=
    map snd (filter (fun p => negb (fst p)) (combine (marks L B) B)).

  Lemma marks_spec L B :
    marks L B = map (fun y => existsb (fun x => th x y) L) B.
  Proof.
    induction L as [|x L IH]; simpl; [reflexivity|].
    rewrite IH. clear IH.
    induction B as [|y B IHB]; simpl; [reflexivity|]. rewrite IHB. reflexivity.
  Qed.

  Theorem null_rows_antijoin L B :
    null_rows L B = antijoin (fun y x => th x y) L B.
  Proof.
    unfold null_rows, antijoin. rewrite marks_spec.
    induction B as [|y B IH]; simpl; [reflexivity|].
    destruct (existsb (fun x => th x y) L); simpl; rewrite ?IH; reflexivity.
  Qed.

  (** The paper's produce-null (Sec. 3.7 pseudocode lines 8-12): build
      entries carry a marker; a hit marks its whole group only "if not
      iterator->matchMarker", i.e. when the FIRST match is unmarked. *)
  Definition mark_all (x : X) (E : list (bool * Y)) : list (bool * Y) :=
    map (fun e => (fst e || th x (snd e), snd e)) E.

  Definition step (E : list (bool * Y)) (x : X) : list (bool * Y) :=
    match find (fun e => th x (snd e)) E with
    | None => E                        (* miss: nothing to mark *)
    | Some e => if fst e then E else mark_all x E
    end.

  Definition null_rows_sc (L : list X) (B : list Y) : list Y :=
    map snd (filter (fun e => negb (fst e))
                    (fold_left step L (map (fun y => (false, y)) B))).

  (** Equi-join keys: the hash table's groups. *)
  Variables (kx : X -> nat) (ky : Y -> nat).
  Hypothesis Hkey : forall x y, th x y = Nat.eqb (kx x) (ky y).

  Definition Uniform (E : list (bool * Y)) : Prop :=
    forall e1 e2, In e1 E -> In e2 E -> ky (snd e1) = ky (snd e2) ->
                  fst e1 = fst e2.

  Lemma mark_all_noop x E :
    (forall e, In e E -> th x (snd e) = true -> fst e = true) ->
    mark_all x E = E.
  Proof.
    intros H. unfold mark_all.
    induction E as [|[b y] E IH]; simpl; [reflexivity|].
    rewrite IH by (intros e Hin; apply H; right; exact Hin).
    destruct (th x y) eqn:T.
    - specialize (H (b, y) (or_introl eq_refl) T). simpl in H. subst b.
      reflexivity.
    - rewrite orb_false_r. reflexivity.
  Qed.

  Lemma step_mark_all E x : Uniform E -> step E x = mark_all x E.
  Proof.
    intros U. unfold step.
    destruct (find (fun e => th x (snd e)) E) as [e|] eqn:F.
    - destruct (fst e) eqn:Fe; [|reflexivity].
      symmetry. apply mark_all_noop. intros e' Hin T'.
      apply find_some in F as [Hine Te].
      rewrite <- Fe. apply U; [assumption|assumption|].
      rewrite Hkey in T', Te. apply Nat.eqb_eq in T', Te. congruence.
    - symmetry. apply mark_all_noop. intros e' Hin T'.
      pose proof (find_none _ _ F e' Hin). simpl in H. congruence.
  Qed.

  Lemma mark_all_uniform x E : Uniform E -> Uniform (mark_all x E).
  Proof.
    unfold Uniform, mark_all. intros U e1 e2 H1 H2 K.
    apply in_map_iff in H1 as [d1 [<- I1]]. apply in_map_iff in H2 as [d2 [<- I2]].
    simpl in *. rewrite (U d1 d2 I1 I2 K), !Hkey, K. reflexivity.
  Qed.

  Lemma fold_step L E :
    Uniform E -> fold_left step L E = fold_left (fun E x => mark_all x E) L E.
  Proof.
    revert E. induction L as [|x L IH]; intros E U; simpl; [reflexivity|].
    rewrite step_mark_all by exact U. apply IH, mark_all_uniform, U.
  Qed.

  Lemma fold_mark_all L B (b : Y -> bool) :
    fold_left (fun E x => mark_all x E) L (map (fun y => (b y, y)) B)
    = map (fun y => (b y || existsb (fun x => th x y) L, y)) B.
  Proof.
    revert b. induction L as [|x L IH]; intros b; simpl.
    - apply map_ext. intros y. rewrite orb_false_r. reflexivity.
    - unfold mark_all at 2. rewrite map_map. simpl.
      rewrite (IH (fun y => b y || th x y)).
      apply map_ext. intros y. rewrite orb_assoc. reflexivity.
  Qed.

  (** T12. With key groups, the paper's produce-null completion emits
      exactly the right antijoin B ▷ L. *)
  Theorem null_rows_sc_antijoin L B :
    null_rows_sc L B = antijoin (fun y x => th x y) L B.
  Proof.
    unfold null_rows_sc.
    rewrite fold_step.
    2:{ intros e1 e2 H1 H2 _.
        apply in_map_iff in H1 as [? [<- _]]. apply in_map_iff in H2 as [? [<- _]].
        reflexivity. }
    rewrite (fold_mark_all L B (fun _ => false)). simpl.
    unfold antijoin. induction B as [|y B IH]; simpl; [reflexivity|].
    destruct (existsb (fun x => th x y) L); simpl; rewrite IH; reflexivity.
  Qed.
End Outer.

(** T12'. Without key groups the paper's shortcut is unsound: x=0 matches
    only y=1, x=1 matches everything; B=[1;2], L=[0;1].  The paper's
    algorithm emits [2] as unmatched; the right antijoin is empty. *)
Example shortcut_unsound_with_residual :
  let thr := fun (x y : nat) => match x with 0 => Nat.eqb y 1 | _ => true end in
  null_rows_sc thr [0;1] [1;2] = [2] /\ antijoin (fun y x => thr x y) [0;1] [1;2] = [].
Proof. split; reflexivity. Qed.

(** A null-producing operator between Lookup and Expand (§3.7):
    e((R -> S) ⟖ T) = (R ⋈ S) ⟖ T.  Lowered as semijoin + rejoin, it is
    correct iff the semijoin is EXACT and the rejoin keeps NULL-extended
    rows.  The paper's display ((R ⋉~ S) ⟖ T) ⋈ S fails for two independent
    reasons: the inner rejoin (any semijoin) and Bloom false positives (any
    rejoin). *)
Section OuterRejoin.
  Variables X Y Z : Type.
  Variable rs : X -> Y -> bool.   (* R.k = S.k *)
  Variable rt : X -> Z -> bool.   (* R.k = T.k *)

  (** (filter f R) ⟖ T, with NULL as None. *)
  Definition ro (f : X -> bool) (R : list X) (T : list Z)
    : list (option X * Z) :=
    flat_map (fun x => map (fun t => (Some x, t)) (filter (rt x) T)) (filter f R)
    ++ map (fun t => (None, t))
           (filter (fun t => negb (existsb (fun x => rt x t) (filter f R))) T).

  (** NULL-preserving rejoin with S. *)
  Definition rejoin_keepnull (S : list Y) (P : list (option X * Z))
    : list (option (X * Y) * Z) :=
    flat_map (fun p => match fst p with
                       | None => [(None, snd p)]
                       | Some x => map (fun y => (Some (x, y), snd p)) (filter (rs x) S)
                       end) P.

  (** Specification: (R ⋈ S) ⟖ T. *)
  Definition right_outer_spec (R : list X) (S : list Y) (T : list Z)
    : list (option (X * Y) * Z) :=
    flat_map (fun xy => map (fun t => (Some xy, t)) (filter (rt (fst xy)) T))
             (join rs S R)
    ++ map (fun t => (None, t))
           (filter (fun t => negb (existsb (fun xy => rt (fst xy) t) (join rs S R))) T).

  Lemma map_as_flat_map {A B} (g : A -> B) l : map g l = flat_map (fun a => [g a]) l.
  Proof. induction l; simpl; [reflexivity|]. rewrite IHl. reflexivity. Qed.

  Lemma rejoin_nulls S l :
    rejoin_keepnull S (map (fun t => (None, t)) l) = map (fun t => (None, t)) l.
  Proof. induction l; simpl; [reflexivity|]. rewrite IHl. reflexivity. Qed.

  Lemma existsb_semijoin_join R S t :
    existsb (fun x => rt x t) (filter (fun x => existsb (rs x) S) R)
    = existsb (fun xy => rt (fst xy) t) (join rs S R).
  Proof.
    induction R as [|x R IH]; [reflexivity|].
    unfold join in *; simpl. rewrite existsb_app, <- IH.
    rewrite (existsb_filter_nil (rs x) S). fold (M rs S x).
    destruct (M rs S x) as [|y m]; simpl; [reflexivity|].
    destruct (rt x t) eqn:Rt; simpl; [reflexivity|].
    assert (Hm : existsb (fun xy => rt (fst xy) t) (map (pair x) m) = false).
    { induction m as [|y' m IHm]; simpl; [reflexivity|]. rewrite Rt. exact IHm. }
    rewrite Hm. reflexivity.
  Qed.

  Lemma rejoin_app S a b :
    rejoin_keepnull S (a ++ b) = rejoin_keepnull S a ++ rejoin_keepnull S b.
  Proof. unfold rejoin_keepnull. apply flat_map_app. Qed.

  (** T16. Exact semijoin + NULL-preserving rejoin = (R ⋈ S) ⟖ T (bag). *)
  Theorem exact_semijoin_outer_rejoin R S T :
    Permutation (rejoin_keepnull S (ro (fun x => existsb (rs x) S) R T))
                (right_outer_spec R S T).
  Proof.
    unfold ro, right_outer_spec.
    rewrite rejoin_app. apply Permutation_app.
    2:{ rewrite rejoin_nulls.
        apply perm_of_eq. f_equal. apply filter_ext. intros t.
        rewrite existsb_semijoin_join. reflexivity. }
    unfold rejoin_keepnull.
    rewrite flat_map_flat_map, flat_map_filter.
    unfold join. rewrite flat_map_flat_map.
    apply flat_map_ext_perm. intros x.
    rewrite flat_map_map. simpl.
    rewrite (existsb_filter_nil (rs x) S). fold (M rs S x).
    destruct (M rs S x) as [|y m] eqn:E.
    - simpl. apply perm_of_eq. reflexivity.
    - generalize (y :: m) as l. intros l. rewrite flat_map_map. cbn [fst].
      rewrite (flat_map_ext_eq _ (fun t => flat_map (fun y => [(Some (x, y), t)]) l))
        by (intros t; apply map_as_flat_map).
      rewrite (flat_map_ext_eq (fun y => map (fun t => (Some (x, y), t)) (filter (rt x) T))
                 (fun y => flat_map (fun t => [(Some (x, y), t)]) (filter (rt x) T)))
        by (intros y'; apply map_as_flat_map).
      apply (flat_map_swap (fun t y => [(Some (x, y), t)])).
  Qed.
End OuterRejoin.

(** The inner rejoin is wrong even with an exact semijoin: R = S = [],
    T = [7]; spec = [(NULL, 7)]. *)
Example inner_rejoin_drops_nulls :
  let R : list nat := [] in let S : list nat := [] in let T := [7] in
  let P := ro Nat.eqb (fun x => existsb (Nat.eqb x) S) R T in
  flat_map (fun p => match fst p with
                     | None => []
                     | Some x => map (fun y => (Some (x, y), snd p)) (filter (Nat.eqb x) S)
                     end) P = []
  /\ right_outer_spec Nat.eqb Nat.eqb R S T = [(None, 7)].
Proof. split; reflexivity. Qed.

(** A Bloom false positive breaks every rejoin: R = [1], S = [], T = [1],
    the filter passes 1.  Spec (R ⋈ S) ⟖ T = [(NULL, 1)]: t was "matched"
    by a row that the rejoin then removes, so its NULL row is never made. *)
Example bloom_breaks_every_rejoin :
  let R := [1] in let S : list nat := [] in let T := [1] in
  let bloom := fun _ : nat => true in
  rejoin_keepnull Nat.eqb S (ro Nat.eqb bloom R T) = []
  /\ right_outer_spec Nat.eqb Nat.eqb R S T = [(None, 1)]
  /\ rejoin_keepnull Nat.eqb S (ro Nat.eqb (fun x => existsb (Nat.eqb x) S) R T)
     = [(None, 1)].
Proof. repeat split; reflexivity. Qed.

(* ------------------------------------------------------------------ *)
(** ** 8b. The repo's lowering shape: semijoin (RL-Check), then other
       joins, then the rejoin (RL-Join) on the same occurrence.  The early
       semijoin is absorbed by the rejoin as long as the key columns stay
       in the row (the prefix heading only grows). *)

Theorem semijoin_absorbed_through_join {X Y Z} (th : X -> Y -> bool)
        (tc : X -> Z -> bool) (B : list Y) (C : list Z) (L : list X) :
  join (fun p y => th (fst p) y) B (join tc C (semijoin th B L))
  = join (fun p y => th (fst p) y) B (join tc C L).
Proof.
  unfold join, semijoin. induction L as [|x L IH]; simpl; [reflexivity|].
  rewrite (existsb_filter_nil (th x) B). fold (M th B x).
  destruct (M th B x) eqn:E; simpl; rewrite !flat_map_app, IH; [|reflexivity].
  assert (Hx : flat_map (fun p => map (pair p) (M (fun p y => th (fst p) y) B p))
                        (map (pair x) (M tc C x)) = []).
  { rewrite flat_map_map. apply flat_map_nil. intros z.
    change (M (fun p y => th (fst p) y) B (x, z)) with (M th B x).
    rewrite E. reflexivity. }
  rewrite Hx. reflexivity.
Qed.

(* ------------------------------------------------------------------ *)
(** ** 9. Eq. (4) read as a result equivalence *)

(** T13. [head(R -> S) ≡ R] is false as an equivalence of results:
    an R row with no S match is dropped by Lookup.  It holds only as a
    statement about headings (H(R -> S) = H(R)), or for produce-all.
    Witness with a genuine equi-join edge (footnote 3). *)
Example eq4_not_result_equivalence :
  map fst (lookup Nat.eqb [1] [0]) <> [0].
Proof. simpl. discriminate. Qed.

(* ------------------------------------------------------------------ *)
(** ** 10. Cost *)

(** One Lookup: L&E probes once per input row; semijoin + rejoin probes
    once per input row plus once per surviving row. *)
Definition probes_LE {X} (L : list X) := length L.
Definition probes_SJ_J {X Y} (th : X -> Y -> bool) B (L : list X) :=
  length L + length (semijoin th B L).

(** T14. For ONE Lookup the overhead is exactly the surviving rows: at most
    2x, and zero iff nothing survives.  (The paper's "factor of two",
    §3.4, is about Yannakakis semijoin passes, a different comparison.) *)
Theorem probes_single {X Y} (th : X -> Y -> bool) B L :
  probes_SJ_J th B L <= 2 * probes_LE L
  /\ (probes_SJ_J th B L = probes_LE L <-> semijoin th B L = []).
Proof.
  unfold probes_LE, probes_SJ_J. split.
  - pose proof (filter_length_le (fun x => existsb (th x) B) L).
    unfold semijoin. lia.
  - rewrite <- length_zero_iff_nil. lia.
Qed.

(** T15. For the semijoin + separate rejoin lowering of whole plans, the
    2x bound is false: with a build that stores iterators (Fig. 4) the
    rejoin re-probes once per partial result.  R1 = n×{1},
    R2 = {(1,b) | b<n}, R3 = {b<n}: L&E probes 2n times; semijoin + rejoin
    probes n²+3n times (here n = 6 and n = 20).  (A lowering that
    materializes R2 ⋈ R3 does not re-probe; it pays build size instead.) *)
Definition fig4_probes_LE {X Y} (R1 : list X) (R2 : list Y) :=
  length R2 + length R1.
Definition fig4_probes_SJJ {X Y Z} (t12 : X -> Y -> bool) (t23 : Y -> Z -> bool)
           R1 R2 R3 :=
  let R2' := semijoin t23 R3 R2 in
  let R1' := semijoin t12 R2' R1 in
  length R2 + length R1 + length R1' + length (join t12 R2' R1').

Example fig4_probe_blowup :
  let inst n := (repeat 1 n, map (fun b => (1, b)) (seq 0 n), seq 0 n) in
  let t12 := fun a (y : nat * nat) => Nat.eqb a (fst y) in
  let t23 := fun (y : nat * nat) c => Nat.eqb (snd y) c in
  (let '(R1, R2, R3) := inst 6 in
   fig4_probes_LE R1 R2 = 12 /\ fig4_probes_SJJ t12 t23 R1 R2 R3 = 54)
  /\ (let '(R1, R2, R3) := inst 20 in
   fig4_probes_LE R1 R2 = 40 /\ fig4_probes_SJJ t12 t23 R1 R2 R3 = 460).
Proof. vm_compute. repeat split; reflexivity. Qed.
