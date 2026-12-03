(** * Hash buckets and deduplication that compute exactly the list functions they replace

    The run checker re-evaluates a Physical program on the database of one
    GPU run.  The interpreters of [RA.v] and [Group.v] scan a whole relation
    per row (joins, semijoins, anti-joins, groups) and deduplicate by
    pairwise comparison, which is quadratic.  This file gives the two tools
    that make the evaluation near linear without new reasoning about sets:

    - [index hash l] is a binary trie ([FMapPositive]) of buckets, and
      [bucket_index] proves that a bucket is the sublist of [l] with that hash,
      in order.  A scan [filter P l] can then be replaced by a scan of one
      bucket whenever [P] implies the hash ([filter_bucket]).
    - [fdedup eqb hash l] computes [dedup eqb l] *exactly* (the same list,
      [fdedup_eq]) for a transitive [eqb] that the hash respects.

    The hash is any function: no property of it is assumed, so a bad hash is
    slow, never wrong.  [hkey] is the hash used throughout: [W] = 22 bits of
    each component, combined by rotate-and-xor, read as a positive of exactly
    [W + 1] bits, so every trie has depth [W]. *)

From Stdlib Require Import List Bool PArith FMapPositive.
Import ListNotations.
From MiniLinq Require Import Rows.

Module PM := PositiveMap.

(** ** Buckets *)

Section Index.
Context {A : Type} (hash : A -> positive).

Definition bucket (m : PM.t (list A)) (k : positive) : list A :=
  match PM.find k m with Some l => l | None => [] end.

Fixpoint index (l : list A) : PM.t (list A) :=
  match l with
  | [] => PM.empty _
  | x :: l' => let m := index l' in PM.add (hash x) (x :: bucket m (hash x)) m
  end.

Lemma bucket_index l k : bucket (index l) k = filter (fun y => Pos.eqb (hash y) k) l.
Proof.
  induction l as [|x l IH]; simpl.
  - unfold bucket. rewrite PM.gempty. reflexivity.
  - unfold bucket at 1. destruct (Pos.eqb_spec (hash x) k) as [<-|Hne].
    + rewrite PM.gss. f_equal. rewrite <- IH. reflexivity.
    + rewrite PM.gso by congruence. exact IH.
Qed.

(** A filter whose test implies the hash reads only the bucket. *)
Lemma filter_bucket (P : A -> bool) k l :
  (forall y, In y l -> P y = true -> hash y = k) ->
  filter P (bucket (index l) k) = filter P l.
Proof.
  intros HP. rewrite bucket_index. induction l as [|y l IH]; simpl; auto.
  assert (IH' := IH (fun z Hz => HP z (or_intror Hz))).
  destruct (Pos.eqb_spec (hash y) k) as [E|E]; simpl.
  - destruct (P y); [f_equal|]; exact IH'.
  - destruct (P y) eqn:Py; [exfalso; apply E; apply HP; [left; reflexivity|exact Py]|exact IH'].
Qed.

Lemma existsb_bucket (P : A -> bool) k l :
  (forall y, In y l -> P y = true -> hash y = k) ->
  existsb P (bucket (index l) k) = existsb P l.
Proof.
  intros HP. rewrite bucket_index. induction l as [|y l IH]; simpl; auto.
  assert (IH' := IH (fun z Hz => HP z (or_intror Hz))).
  destruct (Pos.eqb_spec (hash y) k) as [E|E]; simpl.
  - rewrite IH'. reflexivity.
  - destruct (P y) eqn:Py; [exfalso; apply E; apply HP; [left; reflexivity|exact Py]|exact IH'].
Qed.

Lemma flat_map_bucket {B} (g : A -> list B) k l :
  (forall y, In y l -> g y <> [] -> hash y = k) ->
  flat_map g (bucket (index l) k) = flat_map g l.
Proof.
  intros HP. rewrite bucket_index. induction l as [|y l IH]; simpl; auto.
  assert (IH' := IH (fun z Hz => HP z (or_intror Hz))).
  destruct (Pos.eqb_spec (hash y) k) as [E|E]; simpl.
  - rewrite IH'. reflexivity.
  - destruct (g y) eqn:Gy; [exact IH'|]. exfalso. apply E. apply HP; [left; reflexivity|]. rewrite Gy. discriminate.
Qed.

(** ** Deduplication *)

Context (eqb : A -> A -> bool).
Hypothesis eqb_trans : forall x y z, eqb x y = true -> eqb y z = true -> eqb x z = true.
Hypothesis eqb_hash : forall x y, eqb x y = true -> hash y = hash x.

Lemma existsb_dedup x l : existsb (eqb x) (dedup eqb l) = existsb (eqb x) l.
Proof.
  induction l as [|y l IH]; simpl; auto.
  destruct (existsb (eqb y) l) eqn:Ey; simpl.
  - rewrite IH. destruct (eqb x y) eqn:Exy; simpl; auto.
    apply existsb_exists in Ey as [z [Hz Ez]]. apply existsb_exists. exists z. split; auto.
    eapply eqb_trans; eauto.
  - rewrite IH. reflexivity.
Qed.

Fixpoint fdedup_m (l : list A) : list A * PM.t (list A) :=
  match l with
  | [] => ([], PM.empty _)
  | x :: l' =>
      let (o, m) := fdedup_m l' in
      let b := bucket m (hash x) in
      if existsb (eqb x) b then (o, m) else (x :: o, PM.add (hash x) (x :: b) m)
  end.

Definition fdedup (l : list A) : list A := fst (fdedup_m l).

Lemma fdedup_m_spec l :
  fst (fdedup_m l) = dedup eqb l /\
  forall k, bucket (snd (fdedup_m l)) k = filter (fun y => Pos.eqb (hash y) k) (fst (fdedup_m l)).
Proof.
  induction l as [|x l [IH1 IH2]]; simpl.
  - split; auto. intros k. unfold bucket. rewrite PM.gempty. reflexivity.
  - destruct (fdedup_m l) as [o m]. simpl in *.
    assert (Ex : existsb (eqb x) (bucket m (hash x)) = existsb (eqb x) l).
    { rewrite IH2, <- (existsb_dedup x l), <- IH1. clear IH1 IH2.
      induction o as [|y o IHo]; simpl; auto.
      destruct (Pos.eqb_spec (hash y) (hash x)) as [E|E]; simpl.
      - rewrite IHo. reflexivity.
      - destruct (eqb x y) eqn:Exy; [exfalso; apply E; apply eqb_hash; exact Exy|exact IHo]. }
    rewrite Ex. destruct (existsb (eqb x) l); simpl.
    + split; auto.
    + split; [f_equal; exact IH1|]. intros k. unfold bucket at 1.
      destruct (Pos.eqb_spec (hash x) k) as [<-|Hne].
      * rewrite PM.gss. f_equal. apply IH2.
      * rewrite PM.gso by congruence. apply IH2.
Qed.

Lemma fdedup_eq l : fdedup l = dedup eqb l.
Proof. apply fdedup_m_spec. Qed.

End Index.

(** ** Hash keys *)

Definition W : nat := 22.

(** The low [n] bits of [p], least significant first, padded with [false]. *)
Fixpoint pbits (n : nat) (p : positive) : list bool :=
  match n with
  | O => []
  | S n' =>
      match p with
      | xI q => true :: pbits n' q
      | xO q => false :: pbits n' q
      | xH => true :: repeat false n'
      end
  end.

Fixpoint xorb_list (a b : list bool) : list bool :=
  match a, b with
  | x :: a', y :: b' => xorb x y :: xorb_list a' b'
  | _, [] => a
  | [], _ => b
  end.

Definition rot (b : list bool) : list bool := skipn 7 b ++ firstn 7 b.

Fixpoint to_pos (b : list bool) : positive :=
  match b with
  | [] => xH
  | true :: b' => xI (to_pos b')
  | false :: b' => xO (to_pos b')
  end.

(** A key of a list of components, each given by its [W] bits. *)
Definition hkey (bits : list (list bool)) : positive :=
  to_pos (fold_right (fun c acc => xorb_list c (rot acc)) (repeat false W) bits).
