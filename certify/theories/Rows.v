(** * Named rows, the option monad and finite-list combinators

    A row (a valuation, or a named tuple of AHV, denotation.tex:6-14) is an
    association list from names to values.  Its observable content is
    [lookup]; the relational denotations and the interpreters share the row
    operations ([update], [restrict], [merge]) so that both sides build the
    same representative of a row.

    The combinators below are written so that the recursive calls of nested
    fixpoints in [CQ.v], [RA.v] and [Relational.v] pass the guard checker
    (the function argument is uniform), and each has a specification lemma
    used by the interpreter/denotation link proofs. *)

From Stdlib Require Import List String Bool.
Import ListNotations.

Definition bind {A B} (o : option A) (f : A -> option B) : option B :=
  match o with Some a => f a | None => None end.

Notation "x <- m ;; k" := (bind m (fun x => k))
  (at level 61, m at next level, right associativity).

Lemma bind_some {A B} (o : option A) (f : A -> option B) b :
  bind o f = Some b -> exists a, o = Some a /\ f a = Some b.
Proof. destruct o; simpl; eauto; discriminate. Qed.

Definition mem (x : string) (xs : list string) : bool := existsb (String.eqb x) xs.

Lemma mem_In x xs : mem x xs = true <-> In x xs.
Proof.
  unfold mem. rewrite existsb_exists. split.
  - intros [y [Hy E]]. apply String.eqb_eq in E. subst. exact Hy.
  - intros Hx. exists x. split; auto. apply String.eqb_refl.
Qed.

Section Rows.
Context {V : Type}.

Definition row := list (string * V).

Fixpoint lookup (r : row) (x : string) : option V :=
  match r with
  | [] => None
  | (y, v) :: r' => if String.eqb x y then Some v else lookup r' x
  end.

Definition remove_key (x : string) (r : row) : row :=
  filter (fun p => negb (String.eqb x (fst p))) r.

(** [rho[x |-> v]] (denotation.tex:71,77). *)
Definition update (r : row) (x : string) (v : V) : row := (x, v) :: remove_key x r.

(** [t[U]] (denotation.tex:8): keep the named entries. *)
Definition restrict (r : row) (keep : list string) : row :=
  filter (fun p => mem (fst p) keep) r.

Definition dom (r : row) : list string := map fst r.

(** The union of two compatible rows: [t] with [t[V] = l] and [t[W] = m]. *)
Definition merge (l m : row) : row :=
  l ++ filter (fun p => negb (mem (fst p) (dom l))) m.

(** Lexical environment for Rust: query values first, then host names. *)
Definition env (h rho : row) : string -> option V :=
  fun x => match lookup rho x with Some v => Some v | None => lookup h x end.

Fixpoint assoc {A} (l : list (string * A)) (x : string) : option A :=
  match l with
  | [] => None
  | (y, a) :: l' => if String.eqb x y then Some a else assoc l' x
  end.

End Rows.

Arguments row : clear implicits.

(** ** Option-monadic list combinators *)

Fixpoint mapM {A B} (f : A -> option B) (l : list A) : option (list B) :=
  match l with
  | [] => Some []
  | x :: l' => y <- f x ;; ys <- mapM f l' ;; Some (y :: ys)
  end.

Fixpoint flat_mapM {A B} (f : A -> option (list B)) (l : list A) : option (list B) :=
  match l with
  | [] => Some []
  | x :: l' => ys <- f x ;; zs <- flat_mapM f l' ;; Some (ys ++ zs)
  end.

(** Strict boolean quantifiers: every element is evaluated, so [Some] means
    that no evaluation met [None]. *)
Fixpoint forallM {A} (f : A -> option bool) (l : list A) : option bool :=
  match l with
  | [] => Some true
  | x :: l' => b <- f x ;; c <- forallM f l' ;; Some (b && c)
  end.

Fixpoint existsM {A} (f : A -> option bool) (l : list A) : option bool :=
  match l with
  | [] => Some false
  | x :: l' => b <- f x ;; c <- existsM f l' ;; Some (b || c)
  end.

(** First nonempty result, evaluating later elements only when needed. *)
Fixpoint firstM {A B} (f : A -> option (list B)) (l : list A) : option (list B) :=
  match l with
  | [] => Some []
  | x :: l' =>
      ys <- f x ;;
      match ys with
      | [] => firstM f l'
      | _ :: _ => Some ys
      end
  end.

(** Prop counterparts, structurally recursive so they can carry nested
    recursive calls. *)
Fixpoint all_P {A} (P : A -> Prop) (l : list A) : Prop :=
  match l with [] => True | x :: l' => P x /\ all_P P l' end.

Fixpoint any_P {A} (P : A -> Prop) (l : list A) : Prop :=
  match l with [] => False | x :: l' => P x \/ any_P P l' end.

Fixpoint first_P {A B} (P : A -> B -> Prop) (l : list A) (y : B) : Prop :=
  match l with
  | [] => False
  | x :: l' => P x y \/ ((forall z, ~ P x z) /\ first_P P l' y)
  end.

Lemma all_P_iff {A} (P : A -> Prop) l : all_P P l <-> forall x, In x l -> P x.
Proof.
  induction l as [|x l IH]; simpl; split; try tauto.
  - intros [Hx Hl] y [<-|Hy]; auto. apply IH; auto.
  - intros Hall. split; auto. apply IH; auto.
Qed.

Lemma any_P_iff {A} (P : A -> Prop) l : any_P P l <-> exists x, In x l /\ P x.
Proof.
  induction l as [|x l IH]; simpl; split.
  - tauto.
  - intros [y [[] _]].
  - intros [Hx|Hl]; eauto. apply IH in Hl as [y [Hy Py]]. eauto.
  - intros [y [[<-|Hy] Py]]; auto. right. apply IH. eauto.
Qed.

Lemma mapM_spec {A B} (f : A -> option B) l out :
  mapM f l = Some out ->
  forall y, In y out <-> exists x, In x l /\ f x = Some y.
Proof.
  revert out. induction l as [|x l IH]; simpl; intros out E y.
  - inversion E; subst. simpl. split; [tauto|]. intros [z [[] _]].
  - apply bind_some in E as [z [Ez E]].
    apply bind_some in E as [zs [Ezs E]]. inversion E; subst.
    specialize (IH zs Ezs y). simpl. split.
    + intros [<-|Hy]; [eauto|]. apply IH in Hy as [w [Hw Ew]]. eauto.
    + intros [w [[<-|Hw] Ew]].
      * left. congruence.
      * right. apply IH. eauto.
Qed.

Lemma flat_mapM_spec {A B} (f : A -> option (list B)) (P : A -> B -> Prop) l out :
  Forall (fun x => forall ys, f x = Some ys -> forall y, In y ys <-> P x y) l ->
  flat_mapM f l = Some out ->
  forall y, In y out <-> exists x, In x l /\ P x y.
Proof.
  revert out. induction l as [|x l IH]; simpl; intros out Hf E y.
  - inversion E; subst. simpl. split; [tauto|]. intros [z [[] _]].
  - inversion Hf as [|? ? Hx Hl]; subst.
    apply bind_some in E as [ys [Eys E]].
    apply bind_some in E as [zs [Ezs E]]. inversion E; subst.
    specialize (IH zs Hl Ezs y). specialize (Hx ys Eys y).
    rewrite in_app_iff. split.
    + intros [Hy|Hy].
      * exists x. split; auto. apply Hx. exact Hy.
      * apply IH in Hy as [w [Hw Pw]]. eauto.
    + intros [w [[<-|Hw] Pw]].
      * left. apply Hx. exact Pw.
      * right. apply IH. eauto.
Qed.

Lemma forallM_spec {A} (f : A -> option bool) (P : A -> Prop) l b :
  Forall (fun x => forall c, f x = Some c -> (c = true <-> P x)) l ->
  forallM f l = Some b -> (b = true <-> all_P P l).
Proof.
  revert b. induction l as [|x l IH]; simpl; intros b Hf E.
  - inversion E; subst. tauto.
  - inversion Hf as [|? ? Hx Hl]; subst.
    apply bind_some in E as [c [Ec E]].
    apply bind_some in E as [d [Ed E]]. inversion E; subst.
    specialize (IH d Hl Ed). specialize (Hx c Ec).
    rewrite andb_true_iff. tauto.
Qed.

Lemma existsM_spec {A} (f : A -> option bool) (P : A -> Prop) l b :
  Forall (fun x => forall c, f x = Some c -> (c = true <-> P x)) l ->
  existsM f l = Some b -> (b = true <-> any_P P l).
Proof.
  revert b. induction l as [|x l IH]; simpl; intros b Hf E.
  - inversion E; subst. split; [discriminate|tauto].
  - inversion Hf as [|? ? Hx Hl]; subst.
    apply bind_some in E as [c [Ec E]].
    apply bind_some in E as [d [Ed E]]. inversion E; subst.
    specialize (IH d Hl Ed). specialize (Hx c Ec).
    rewrite orb_true_iff. tauto.
Qed.

Lemma firstM_spec {A B} (f : A -> option (list B)) (P : A -> B -> Prop) l out :
  Forall (fun x => forall ys, f x = Some ys -> forall y, In y ys <-> P x y) l ->
  firstM f l = Some out ->
  forall y, In y out <-> first_P P l y.
Proof.
  revert out. induction l as [|x l IH]; simpl; intros out Hf E y.
  - inversion E; subst. simpl. tauto.
  - inversion Hf as [|? ? Hx Hl]; subst.
    apply bind_some in E as [ys [Eys E]].
    pose proof (Hx ys Eys) as Hys.
    destruct ys as [|y0 ys'].
    + specialize (IH out Hl E y). rewrite IH. split.
      * intros Hy. right. split; auto. intros z Hz. apply Hys in Hz. destruct Hz.
      * intros [Hy|[_ Hy]]; auto. apply Hys in Hy. destruct Hy.
    + inversion E; subst. split.
      * intros Hy. left. apply Hys. exact Hy.
      * intros [Hy|[Hnone _]].
        -- apply Hys. exact Hy.
        -- exfalso. apply (Hnone y0). apply Hys. simpl. auto.
Qed.

(** ** Deduplication by a sound decision procedure *)

Fixpoint dedup {A} (eqb : A -> A -> bool) (l : list A) : list A :=
  match l with
  | [] => []
  | x :: l' => if existsb (eqb x) l' then dedup eqb l' else x :: dedup eqb l'
  end.

Lemma dedup_In {A} (eqb : A -> A -> bool) :
  (forall a b, eqb a b = true -> a = b) ->
  forall l y, In y (dedup eqb l) <-> In y l.
Proof.
  intros Heq l. induction l as [|x l IH]; simpl; intros y; [tauto|].
  destruct (existsb (eqb x) l) eqn:E.
  - rewrite IH. split; auto. intros [<-|Hy]; auto.
    apply existsb_exists in E as [z [Hz Ez]]. apply Heq in Ez. subst. exact Hz.
  - simpl. rewrite IH. tauto.
Qed.

Fixpoint list_eqb {A} (eqb : A -> A -> bool) (l m : list A) : bool :=
  match l, m with
  | [], [] => true
  | x :: l', y :: m' => eqb x y && list_eqb eqb l' m'
  | _, _ => false
  end.

Lemma list_eqb_sound {A} (eqb : A -> A -> bool) :
  (forall a b, eqb a b = true -> a = b) ->
  forall l m, list_eqb eqb l m = true -> l = m.
Proof.
  intros Heq l. induction l as [|x l IH]; intros [|y m]; simpl; try discriminate; auto.
  intros E. apply andb_true_iff in E as [E1 E2]. f_equal; auto.
Qed.

Lemma in_flat_map_singleton {A B} (f : A -> option B) l y :
  In y (flat_map (fun x => match f x with Some z => [z] | None => [] end) l) <->
  exists x, In x l /\ f x = Some y.
Proof.
  rewrite in_flat_map. split.
  - intros [x [Hx Hy]]. destruct (f x) eqn:E; simpl in Hy; [|destruct Hy].
    destruct Hy as [<-|[]]. eauto.
  - intros [x [Hx E]]. exists x. rewrite E. simpl. auto.
Qed.
