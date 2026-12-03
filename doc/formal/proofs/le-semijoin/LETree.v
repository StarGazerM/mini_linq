(** * Lookup & Expand over an arbitrary join tree (paper Sec. 3.4, Fig. 4,
      Fig. 5): every node is a relation; every edge carries the join
      predicate between a parent tuple and a child tuple.  The build of a
      node stores, per child, the iterator (match group) into the child's
      build — Fig. 4 generalized to any depth and fan-out.

      Proved:
      - [estar_build]: expanding every stored iterator yields exactly the
        tree join (list equality).
      - [heads_build]: the surviving root tuples are exactly the bottom-up
        semijoin reduction (Yannakakis' forward pass) — each Lookup is a
        semijoin.
      - [no_dangling]: every record reachable in a build has at least one
        complete expansion (two-phase: Expand never produces a dangling
        partial result).

    Tuples share one type [T] (a tuple of a wide schema); this loses no
    generality for the semantics and keeps the nesting first-order. *)

From Stdlib Require Import List Bool.
Import ListNotations.

Section Tree.
  Variable T : Type.

  Inductive tree : Type :=
  | Node : list T -> list ((T -> T -> bool) * tree) -> tree.

  (** A build record: a tuple and, per child edge, the stored iterator
      (the match group in the child's build). *)
  Inductive rec : Type := Rec : T -> list (list rec) -> rec.

  Definition rhead (r : rec) : T := let '(Rec x _) := r in x.

  Definition nonempty {A} (l : list A) : bool :=
    match l with [] => false | _ => true end.

  (** Build bottom-up: a node's record survives only if every child
      Lookup hits (Lookup = filter by nonempty match group). *)
  Fixpoint build (t : tree) : list rec :=
    match t with
    | Node R es =>
        let fix groups (es : list ((T -> T -> bool) * tree)) (x : T)
            : list (list rec) :=
          match es with
          | [] => []
          | (th, c) :: es' =>
              filter (fun r => th x (rhead r)) (build c) :: groups es' x
          end in
        flat_map (fun x => let gs := groups es x in
                           if forallb nonempty gs then [Rec x gs] else []) R
    end.

  (** Expand everything: a record expands to every combination of the
      expansions of its stored groups.  Answers are tuple lists in
      preorder. *)
  Fixpoint expand_rec (r : rec) : list (list T) :=
    match r with
    | Rec x gs =>
        let fix prod (gs : list (list rec)) : list (list T) :=
          match gs with
          | [] => [[]]
          | g :: gs' =>
              flat_map (fun a => map (app a) (prod gs'))
                       (flat_map expand_rec g)
          end in
        map (cons x) (prod gs)
    end.

  Definition hd_ok (th : T -> T -> bool) (x : T) (a : list T) : bool :=
    match a with [] => false | h :: _ => th x h end.

  (** Specification: the join over the tree, written directly. *)
  Fixpoint answers (t : tree) : list (list T) :=
    match t with
    | Node R es =>
        let fix prod (es : list ((T -> T -> bool) * tree)) (x : T)
            : list (list T) :=
          match es with
          | [] => [[]]
          | (th, c) :: es' =>
              flat_map (fun a => map (app a) (prod es' x))
                       (filter (hd_ok th x) (answers c))
          end in
        flat_map (fun x => map (cons x) (prod es x)) R
    end.

  (** Specification: bottom-up semijoin reduction.  A tuple survives iff
      for every child edge some surviving child tuple matches. *)
  Fixpoint reduced (t : tree) : list T :=
    match t with
    | Node R es =>
        let fix ok (es : list ((T -> T -> bool) * tree)) (x : T) : bool :=
          match es with
          | [] => true
          | (th, c) :: es' => existsb (th x) (reduced c) && ok es' x
          end in
        filter (ok es) R
    end.

  (* ---------------------------------------------------------------- *)
  (** Stand-alone versions of the local fixpoints, for reasoning. *)

  Fixpoint groups (es : list ((T -> T -> bool) * tree)) (x : T)
    : list (list rec) :=
    match es with
    | [] => []
    | (th, c) :: es' => filter (fun r => th x (rhead r)) (build c) :: groups es' x
    end.

  Fixpoint prod_g (gs : list (list rec)) : list (list T) :=
    match gs with
    | [] => [[]]
    | g :: gs' => flat_map (fun a => map (app a) (prod_g gs'))
                           (flat_map expand_rec g)
    end.

  Fixpoint prod_e (es : list ((T -> T -> bool) * tree)) (x : T)
    : list (list T) :=
    match es with
    | [] => [[]]
    | (th, c) :: es' => flat_map (fun a => map (app a) (prod_e es' x))
                                 (filter (hd_ok th x) (answers c))
    end.

  Fixpoint ok_e (es : list ((T -> T -> bool) * tree)) (x : T) : bool :=
    match es with
    | [] => true
    | (th, c) :: es' => existsb (th x) (reduced c) && ok_e es' x
    end.

  Lemma build_eq R es :
    build (Node R es)
    = flat_map (fun x => if forallb nonempty (groups es x)
                         then [Rec x (groups es x)] else []) R.
  Proof. reflexivity. Qed.

  Lemma expand_rec_eq x gs : expand_rec (Rec x gs) = map (cons x) (prod_g gs).
  Proof. reflexivity. Qed.

  Lemma answers_eq R es :
    answers (Node R es) = flat_map (fun x => map (cons x) (prod_e es x)) R.
  Proof. reflexivity. Qed.

  Lemma reduced_eq R es : reduced (Node R es) = filter (ok_e es) R.
  Proof. reflexivity. Qed.

  (** Nested induction principle for [tree]. *)
  Definition tree_ind' (P : tree -> Prop)
    (H : forall R es, Forall (fun e => P (snd e)) es -> P (Node R es)) :
    forall t, P t :=
    fix f t :=
      match t with
      | Node R es =>
          H R es ((fix g es : Forall (fun e => P (snd e)) es :=
                     match es with
                     | [] => Forall_nil _
                     | (th, c) :: es' =>
                         @Forall_cons _ (fun e => P (snd e)) (th, c) es' (f c) (g es')
                     end) es)
      end.

  (* ---------------------------------------------------------------- *)
  (** Helper lemmas *)

  Lemma flat_map_ext_eq {A B} (f g : A -> list B) l :
    (forall a, f a = g a) -> flat_map f l = flat_map g l.
  Proof. intros H. induction l; simpl; [reflexivity|]. rewrite H, IHl. reflexivity. Qed.

  Lemma flat_map_nil {A B} (f : A -> list B) l :
    (forall a, f a = []) -> flat_map f l = [].
  Proof. intros H. induction l; simpl; [reflexivity|]. rewrite H, IHl. reflexivity. Qed.

  Lemma prod_g_dead gs : forallb nonempty gs = false -> prod_g gs = [].
  Proof.
    induction gs as [|g gs IH]; simpl; [discriminate|].
    destruct g as [|r g]; simpl; [reflexivity|].
    intros H. rewrite IH by exact H. apply flat_map_nil. reflexivity.
  Qed.

  (** Every expansion of a record starts with its own tuple. *)
  Lemma filter_expand_rec th x r :
    filter (hd_ok th x) (expand_rec r)
    = if th x (rhead r) then expand_rec r else [].
  Proof.
    destruct r as [y gs]. rewrite expand_rec_eq. simpl.
    induction (prod_g gs) as [|a l IH]; simpl.
    - destruct (th x y); reflexivity.
    - destruct (th x y); simpl; rewrite IH; reflexivity.
  Qed.

  Lemma flat_map_expand_filter th x l :
    flat_map expand_rec (filter (fun r => th x (rhead r)) l)
    = filter (hd_ok th x) (flat_map expand_rec l).
  Proof.
    induction l as [|r l IH]; simpl; [reflexivity|].
    rewrite filter_app, filter_expand_rec.
    destruct (th x (rhead r)); simpl; rewrite IH; reflexivity.
  Qed.

  Lemma nonempty_filter (p : T -> bool) l :
    nonempty (filter (fun r => p (rhead r)) l) = existsb p (map rhead l).
  Proof.
    induction l as [|r l IH]; simpl; [reflexivity|].
    destruct (p (rhead r)); simpl; [reflexivity|exact IH].
  Qed.

  (* ---------------------------------------------------------------- *)
  (** Theorems *)

  (** e* of the whole build is the tree join. *)
  Theorem estar_build : forall t, flat_map expand_rec (build t) = answers t.
  Proof.
    apply tree_ind'. intros R es IH.
    rewrite build_eq, answers_eq.
    induction R as [|x R IHR]; simpl; [reflexivity|].
    rewrite flat_map_app, IHR. f_equal.
    assert (Hp : prod_g (groups es x) = prod_e es x).
    { clear IHR. induction es as [|[th c] es IHes]; simpl; [reflexivity|].
      inversion IH as [|? ? Hc Hes]; subst. simpl in Hc.
      rewrite (IHes Hes), flat_map_expand_filter, Hc. reflexivity. }
    destruct (forallb nonempty (groups es x)) eqn:F.
    - change (flat_map expand_rec [Rec x (groups es x)])
        with (expand_rec (Rec x (groups es x)) ++ []).
      rewrite app_nil_r, expand_rec_eq, Hp. reflexivity.
    - simpl. rewrite <- Hp, prod_g_dead by exact F. reflexivity.
  Qed.

  (** The visible tuples of a build are the bottom-up semijoin reduction:
      each Lookup along an edge is a semijoin. *)
  Theorem heads_build : forall t, map rhead (build t) = reduced t.
  Proof.
    apply tree_ind'. intros R es IH.
    rewrite build_eq, reduced_eq.
    assert (Hok : forall x, forallb nonempty (groups es x) = ok_e es x).
    { intros x. induction es as [|[th c] es IHes]; simpl; [reflexivity|].
      inversion IH as [|? ? Hc Hes]; subst. simpl in Hc.
      rewrite nonempty_filter, Hc, (IHes Hes). reflexivity. }
    induction R as [|x R IHR]; simpl; [reflexivity|].
    rewrite map_app, IHR, <- Hok.
    destruct (forallb nonempty (groups es x)); reflexivity.
  Qed.

  Lemma prod_g_live gs :
    forallb nonempty gs = true ->
    (forall g r, In g gs -> In r g -> expand_rec r <> []) ->
    exists w, In w (prod_g gs).
  Proof.
    induction gs as [|g gs IH]; simpl; intros F H.
    - exists []. left. reflexivity.
    - apply andb_prop in F as [Fg Fgs].
      destruct g as [|r g]; [discriminate|].
      destruct (expand_rec r) as [|a ra] eqn:Er.
      { exfalso. apply (H (r :: g) r); [left|left|]; auto. }
      destruct (IH Fgs (fun g' r' Hg Hr => H g' r' (or_intror Hg) Hr)) as [w Hw].
      exists (a ++ w). apply in_flat_map. exists a. split.
      + simpl. rewrite Er. left. reflexivity.
      + apply in_map. exact Hw.
  Qed.

  (** Two-phase: no record in any build is dangling — every one has a
      complete expansion.  Records reachable through stored iterators are
      records of child builds, so this covers every partial expansion. *)
  Theorem no_dangling : forall t r, In r (build t) -> expand_rec r <> [].
  Proof.
    apply (tree_ind' (fun t => forall r, In r (build t) -> expand_rec r <> [])).
    intros R es IH r Hr.
    rewrite build_eq in Hr. apply in_flat_map in Hr as [x [_ Hx]].
    destruct (forallb nonempty (groups es x)) eqn:F; [|contradiction].
    destruct Hx as [<-|[]].
    rewrite expand_rec_eq.
    destruct (prod_g_live (groups es x) F) as [w Hw].
    - intros g r' Hg Hr'. clear F.
      induction es as [|[th c] es IHes]; simpl in Hg; [contradiction|].
      inversion IH as [|? ? Hc Hes]; subst. simpl in Hc.
      destruct Hg as [<-|Hg].
      + apply filter_In in Hr' as [Hr' _]. exact (Hc r' Hr').
      + exact (IHes Hes Hg).
    - destruct (prod_g (groups es x)); [contradiction|]. simpl. discriminate.
  Qed.
End Tree.

Arguments Node {T} _ _.

(** Sanity of the specification [answers] against a brute-force nested
    loop over all four relations, on a branching tree with duplicates and
    dangling tuples: R(a,b) with children S(a,c) [on a] and U(b,_) [on b];
    S has child V(c,_) [on c].  Preorder answer: [r; s; v; u]. *)
Section Sanity.
  Let R := [(1,2);(1,2);(2,3);(4,4)].
  Let S := [(1,5);(1,6);(2,7);(9,9)].
  Let V := [(5,0);(6,0);(6,1);(8,0)].
  Let U := [(2,0);(3,0);(3,1)].
  Let tree4 :=
    Node R [ ((fun r s => Nat.eqb (fst r) (fst s)),
                Node S [((fun s v => Nat.eqb (snd s) (fst v)), Node V [])]);
             ((fun r u => Nat.eqb (snd r) (fst u)), Node U []) ].
  Let brute :=
    flat_map (fun r => flat_map (fun s => flat_map (fun v => flat_map (fun u =>
      if Nat.eqb (fst r) (fst s) && Nat.eqb (snd s) (fst v)
         && Nat.eqb (snd r) (fst u) then [[r; s; v; u]] else []) U) V) S) R.

  Example answers_is_join : answers _ tree4 = brute.
  Proof. vm_compute. reflexivity. Qed.

  Example estar_matches_brute : flat_map (expand_rec _) (build _ tree4) = brute.
  Proof. vm_compute. reflexivity. Qed.

  Example heads_brute :
    map (rhead _) (build _ tree4)
    = filter (fun r => existsb (fun s => Nat.eqb (fst r) (fst s)
                         && existsb (fun v => Nat.eqb (snd s) (fst v)) V) S
                       && existsb (fun u => Nat.eqb (snd r) (fst u)) U) R.
  Proof. vm_compute. reflexivity. Qed.
End Sanity.
