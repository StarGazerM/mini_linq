(** * Constants are pipelined: a mechanized justification of the fix for
      BUG-inner-filter-materialization (round 10).

    Model.
    - Relations are lists: bags in enumeration order.  A persistent layout
      run is a list of rows strongly sorted lexicographically by its layout
      key ([key : Y -> list nat], fields in layout order).  A relation is a
      list of runs (multi-run layouts are concatenations, never globally
      sorted).
    - Old plan, middle atom: [s = let select S if q] is stored, re-indexed
      and probed by the join predicate [th].  Its match group for a left
      row [x] is [M th (filter q S) x] (up to the order of the rebuilt
      index; the bag is what consumers observe).
    - New plan, middle atom: one lookup on the base layout.  Its key is a
      list of operands in layout order, each a stream column of [x] or a
      constant ([operand]).  The runtime searches the half-open interval of
      rows whose key prefix equals the encoded key: the existing
      [radix_run::device::encode_prefix] + per-run [interval] primitive that
      every unfiltered lookup already uses.  Fields after the prefix
      (constants on non-leading columns, ranges, other predicates) are a
      residual test on each match.
    - Root atom: the stream is [filter q S].  Inline evaluation is [filter]
      itself; interval evaluation is the searched slice; a grid of [G]
      blocks takes balanced slices of that interval.
    - Premise (P-Search, not re-proved here): [interval] returns
      [lo = #rows before the key] and [hi = lo + #matches] on a sorted run.
      It is the primitive all current lookups depend on; the fix introduces
      no new search code.

    Results (all [Closed under the global context]):
    - [M_select], [join_select], [semijoin_select], [antijoin_select],
      [filter_shared]: a filter on the looked-up side is absorbed into the
      lookup predicate or kept as a residual test on each match; a filter
      read twice may be evaluated per reader.
    - [match_ops_split], [match_ops_enc]: a mixed constant/stream key in
      layout order tests exactly (join equalities) AND (constant
      equalities), and is equality of the encoded key with the row prefix.
    - [partition3], [interval_is_filter]: on a sorted run the search
      interval of a key prefix is exactly the filtered rows, in run order.
    - [middle_lookup_correct]: new middle lookup = old select-then-probe.
    - [runs_filter]: per-run intervals concatenate to the relation filter.
    - [slices_cover], [slice_len_lower], [slice_len_upper]: balanced
      slicing of an [m]-row interval over [G] blocks covers it exactly, in
      order, and every block gets [m/G] or [m/G + 1] rows.
    - [scan_tiles_cluster]: inline scan tiling of a sorted layout can put
      every match of a leading-prefix constant in one tile.
*)

From Stdlib Require Import List Bool PeanoNat Lia.
From Stdlib Require Import Sorting.Sorted.
Import ListNotations.

Set Implicit Arguments.

(* ------------------------------------------------------------------ *)
(** ** 0. List helpers *)

Lemma filter_ext_eq {A} (p q : A -> bool) (S : list A) :
  (forall y, p y = q y) -> filter p S = filter q S.
Proof. intro H. induction S as [|a S IH]; simpl; auto. rewrite H, IH. auto. Qed.

Lemma filter_filter_and {A} (p q : A -> bool) (S : list A) :
  filter p (filter q S) = filter (fun y => p y && q y) S.
Proof.
  induction S as [|a S IH]; simpl; auto.
  destruct (q a); simpl; destruct (p a); simpl; rewrite IH; auto.
Qed.

Lemma filter_none {A} (f : A -> bool) (S : list A) :
  (forall y, In y S -> f y = false) -> filter f S = [].
Proof.
  induction S as [|a S IH]; intro H; simpl; auto.
  rewrite H by (left; auto). apply IH. intros y Hy. apply H. right. auto.
Qed.

Lemma filter_all {A} (f : A -> bool) (S : list A) :
  (forall y, In y S -> f y = true) -> filter f S = S.
Proof.
  induction S as [|a S IH]; intro H; simpl; auto.
  rewrite H by (left; auto). f_equal. apply IH. intros y Hy. apply H. right. auto.
Qed.

Lemma slice_mid {A} (P Q R : list A) :
  firstn (length Q) (skipn (length P) (P ++ Q ++ R)) = Q.
Proof.
  induction P as [|a P IH]; simpl.
  - induction Q as [|b Q IHQ]; simpl; auto. f_equal. auto.
  - exact IH.
Qed.

(* ------------------------------------------------------------------ *)
(** ** 1. A right-side filter is absorbed into the lookup *)

Section Absorb.
  Variables X Y : Type.

  Definition M (th : X -> Y -> bool) (S : list Y) (x : X) : list Y :=
    filter (th x) S.
  Definition join th S (L : list X) : list (X * Y) :=
    flat_map (fun x => map (pair x) (M th S x)) L.
  Definition semijoin (th : X -> Y -> bool) S (L : list X) : list X :=
    filter (fun x => existsb (th x) S) L.
  Definition antijoin (th : X -> Y -> bool) S (L : list X) : list X :=
    filter (fun x => negb (existsb (th x) S)) L.
  (** Lookup predicate with a constant or residual test on the match. *)
  Definition conj (th : X -> Y -> bool) (q : Y -> bool) : X -> Y -> bool :=
    fun x y => th x y && q y.

  (** Old match group (probe the stored selection) = new match group
      (constant test inside the lookup predicate) = lookup-then-residual. *)
  Theorem M_select th q S x :
    M th (filter q S) x = M (conj th q) S x /\
    M (conj th q) S x = filter q (M th S x).
  Proof.
    unfold M, conj. split.
    - apply filter_filter_and.
    - rewrite filter_filter_and. apply filter_ext_eq. intro y. apply andb_comm.
  Qed.

  Theorem join_select th q S L :
    join th (filter q S) L = join (conj th q) S L.
  Proof.
    unfold join. induction L as [|x L IH]; simpl; auto.
    rewrite (proj1 (M_select th q S x)), IH. reflexivity.
  Qed.

  Lemma existsb_filter (f q : Y -> bool) (S : list Y) :
    existsb f (filter q S) = existsb (fun y => f y && q y) S.
  Proof.
    induction S as [|a S IH]; simpl; auto.
    destruct (q a); simpl; rewrite IH; destruct (f a); auto.
  Qed.

  Theorem semijoin_select th q S L :
    semijoin th (filter q S) L = semijoin (conj th q) S L.
  Proof.
    unfold semijoin, conj. apply filter_ext_eq. intro x. apply existsb_filter.
  Qed.

  Theorem antijoin_select th q S L :
    antijoin th (filter q S) L = antijoin (conj th q) S L.
  Proof.
    unfold antijoin, conj. apply filter_ext_eq. intro x.
    rewrite existsb_filter. reflexivity.
  Qed.

  (** A filter read by two consumers is evaluated per consumer: [filter]
      is a function of its input, so no retention is needed for sharing. *)
  Theorem filter_shared th1 th2 q S (L1 L2 : list X) :
    (join th1 (filter q S) L1, join th2 (filter q S) L2) =
    (join (conj th1 q) S L1, join (conj th2 q) S L2).
  Proof. rewrite !join_select. reflexivity. Qed.
End Absorb.

(* ------------------------------------------------------------------ *)
(** ** 2. Mixed constant/stream keys in layout order *)

Inductive operand := Stream (i : nat) | Const (v : nat).

Definition opnd (o : operand) (x : list nat) : nat :=
  match o with Stream i => nth i x 0 | Const v => v end.

(** Encoded lookup key, one field per operand, in layout order. *)
Definition enc (ops : list operand) (x : list nat) : list nat :=
  map (fun o => opnd o x) ops.

(** The runtime test: every keyed field equals its operand. *)
Fixpoint match_ops (ops : list operand) (x ys : list nat) : bool :=
  match ops, ys with
  | [], _ => true
  | o :: os, y :: ys' => Nat.eqb (opnd o x) y && match_ops os x ys'
  | _ :: _, [] => false
  end.

(** Join part: equalities with stream columns (the old probe key). *)
Fixpoint stream_part (ops : list operand) (x ys : list nat) : bool :=
  match ops, ys with
  | [], _ => true
  | Stream i :: os, y :: ys' => Nat.eqb (nth i x 0) y && stream_part os x ys'
  | Const _ :: os, _ :: ys' => stream_part os x ys'
  | _ :: _, [] => false
  end.

(** Constant part: the old [point select] condition; independent of [x]. *)
Fixpoint const_part (ops : list operand) (ys : list nat) : bool :=
  match ops, ys with
  | [], _ => true
  | Const v :: os, y :: ys' => Nat.eqb v y && const_part os ys'
  | Stream _ :: os, _ :: ys' => const_part os ys'
  | _ :: _, [] => false
  end.

Theorem match_ops_split ops x ys :
  match_ops ops x ys = stream_part ops x ys && const_part ops ys.
Proof.
  revert ys. induction ops as [|o os IH]; intros ys; simpl; auto.
  destruct ys as [|y ys]; destruct o as [i|v]; simpl; auto; rewrite IH.
  - destruct (Nat.eqb (nth i x 0) y), (stream_part os x ys); auto.
  - destruct (Nat.eqb v y), (stream_part os x ys), (const_part os ys); auto.
Qed.

(** The lookup matches a row iff the row's key prefix of the key's length
    equals the encoded key: what [encode_prefix] + [interval] search for. *)
Theorem match_ops_enc ops x ys :
  match_ops ops x ys = true <-> firstn (length ops) ys = enc ops x.
Proof.
  revert ys. induction ops as [|o os IH]; intros ys; simpl.
  - split; auto.
  - destruct ys as [|y ys]; simpl; split; intro H; try discriminate.
    + apply andb_prop in H as [H1 H2]. apply Nat.eqb_eq in H1.
      rewrite H1. f_equal. apply IH. auto.
    + injection H as H1 H2. rewrite H1, Nat.eqb_refl. simpl. apply IH. auto.
Qed.

(* ------------------------------------------------------------------ *)
(** ** 3. Lexicographic order and prefix intervals on a sorted run *)

Fixpoint lcmp (a b : list nat) : comparison :=
  match a, b with
  | [], [] => Eq
  | [], _ :: _ => Lt
  | _ :: _, [] => Gt
  | x :: a', y :: b' =>
      match Nat.compare x y with Eq => lcmp a' b' | c => c end
  end.

Lemma lcmp_eq a b : lcmp a b = Eq -> a = b.
Proof.
  revert b. induction a as [|x a IH]; intros [|y b]; simpl; try discriminate; auto.
  destruct (Nat.compare x y) eqn:E; try discriminate.
  apply Nat.compare_eq in E. subst. intro H. f_equal. auto.
Qed.

Lemma lcmp_refl a : lcmp a a = Eq.
Proof. induction a; simpl; auto. rewrite Nat.compare_refl. auto. Qed.

Lemma lcmp_opp a b : lcmp b a = CompOpp (lcmp a b).
Proof.
  revert b. induction a as [|x a IH]; intros [|y b]; simpl; auto.
  rewrite (Nat.compare_antisym x y).
  destruct (Nat.compare x y); simpl; auto.
Qed.

Lemma lcmp_trans_le a b c :
  lcmp a b <> Gt -> lcmp b c <> Gt -> lcmp a c <> Gt.
Proof.
  revert b c. induction a as [|x a IH]; intros [|y b] [|z c]; simpl;
    try congruence.
  destruct (Nat.compare x y) eqn:Exy; destruct (Nat.compare y z) eqn:Eyz;
    intros H1 H2; try congruence.
  - apply Nat.compare_eq in Exy, Eyz. subst. rewrite Nat.compare_refl. eauto.
  - apply Nat.compare_eq in Exy. subst. rewrite Eyz. discriminate.
  - apply Nat.compare_eq in Eyz. subst. rewrite Exy. discriminate.
  - apply Nat.compare_lt_iff in Exy, Eyz.
    assert (Nat.compare x z = Lt) as -> by (apply Nat.compare_lt_iff; lia).
    discriminate.
Qed.

Lemma lcmp_lt_left a b v : lcmp a b <> Gt -> lcmp b v = Lt -> lcmp a v = Lt.
Proof.
  intros Hab Hbv.
  assert (Hav : lcmp a v <> Gt) by (apply lcmp_trans_le with b; congruence).
  destruct (lcmp a v) eqn:E; try congruence.
  apply lcmp_eq in E. subst. rewrite lcmp_opp, Hbv in Hab. simpl in Hab.
  congruence.
Qed.

Lemma lcmp_gt_right a b v : lcmp a b <> Gt -> lcmp a v = Gt -> lcmp b v = Gt.
Proof.
  intros Hab Hav. destruct (lcmp b v) eqn:E; auto.
  - apply lcmp_eq in E. subst. congruence.
  - exfalso. assert (lcmp a v = Lt) by (apply lcmp_lt_left with b; auto).
    congruence.
Qed.

(** Prefixes of lexicographically ordered keys stay ordered. *)
Lemma lcmp_firstn k a b : lcmp a b <> Gt -> lcmp (firstn k a) (firstn k b) <> Gt.
Proof.
  revert a b. induction k as [|k IH]; intros a b H; simpl.
  - discriminate.
  - destruct a as [|x a]; destruct b as [|y b]; simpl in *; try congruence.
    destruct (Nat.compare x y); auto.
Qed.

Section Interval.
  Variable Y : Type.
  Variable key : Y -> list nat.
  (** Layout order of a run. *)
  Definition le_key (a b : Y) : Prop := lcmp (key a) (key b) <> Gt.

  Variable k : nat.
  Variable v : list nat.
  Definition c3 (y : Y) : comparison := lcmp (firstn k (key y)) v.
  Definition isLt y := match c3 y with Lt => true | _ => false end.
  Definition isEq y := match c3 y with Eq => true | _ => false end.
  Definition isGt y := match c3 y with Gt => true | _ => false end.

  Lemma mono_lt a y : le_key a y -> c3 y = Lt -> c3 a = Lt.
  Proof. intros H. apply lcmp_lt_left. apply lcmp_firstn. exact H. Qed.

  Lemma mono_gt a y : le_key a y -> c3 a = Gt -> c3 y = Gt.
  Proof. intros H. apply lcmp_gt_right. apply lcmp_firstn. exact H. Qed.

  (** A sorted run is (rows before the key) ++ (matches) ++ (rows after). *)
  Theorem partition3 (S : list Y) :
    StronglySorted le_key S ->
    S = filter isLt S ++ filter isEq S ++ filter isGt S.
  Proof.
    induction S as [|a S IH]; intro HS; simpl; auto.
    inversion HS as [|? ? HS' Ha]; subst.
    specialize (IH HS').
    rewrite Forall_forall in Ha.
    unfold isLt at 1, isEq at 1, isGt at 1. destruct (c3 a) eqn:Ea.
    - (* a matches: nothing after a lies before the key *)
      assert (filter isLt S = []) as Hlt.
      { apply filter_none. intros y Hy. unfold isLt.
        destruct (c3 y) eqn:Ey; auto.
        rewrite (mono_lt (Ha y Hy) Ey) in Ea. discriminate. }
      rewrite Hlt in IH |- *. simpl. f_equal. exact IH.
    - simpl. f_equal. exact IH.
    - (* a lies after the key: so does everything after a *)
      assert (forall y, In y S -> c3 y = Gt) as Hgt
          by (intros y Hy; exact (mono_gt (Ha y Hy) Ea)).
      assert (filter isLt S = []) as Hlt
          by (apply filter_none; intros y Hy; unfold isLt; rewrite Hgt; auto).
      assert (filter isEq S = []) as Heq
          by (apply filter_none; intros y Hy; unfold isEq; rewrite Hgt; auto).
      assert (filter isGt S = S) as Hall
          by (apply filter_all; intros y Hy; unfold isGt; rewrite Hgt; auto).
      rewrite Hlt, Heq, Hall. reflexivity.
  Qed.

  (** P-Search interval [lo, lo + n) is exactly the matching rows. *)
  Theorem interval_is_filter (S : list Y) :
    StronglySorted le_key S ->
    firstn (length (filter isEq S)) (skipn (length (filter isLt S)) S)
    = filter isEq S.
  Proof.
    intro HS. pose proof (slice_mid (filter isLt S) (filter isEq S) (filter isGt S)) as H.
    rewrite <- (partition3 HS) in H. exact H.
  Qed.

  Lemma isEq_iff y : isEq y = true <-> firstn k (key y) = v.
  Proof.
    unfold isEq, c3. split.
    - destruct (lcmp _ v) eqn:E; try discriminate. intros _. apply lcmp_eq. auto.
    - intros ->. rewrite lcmp_refl. auto.
  Qed.
End Interval.

(** Middle atom: the single in-kernel lookup on the base run, keyed by the
    mixed operands in layout order, returns exactly the old plan's match
    group of the stored constant selection probed by the join key. *)
Theorem middle_lookup_correct {Y} (key : Y -> list nat) ops x (S : list Y) :
  StronglySorted (le_key key) S ->
  let k := length ops in
  let v := enc ops x in
  firstn (length (filter (isEq key k v) S))
         (skipn (length (filter (isLt key k v) S)) S)
  = M (fun x y => stream_part ops x (key y))
      (filter (fun y => const_part ops (key y)) S) x.
Proof.
  intros HS k v. rewrite (@interval_is_filter Y key k v S HS).
  rewrite (proj1 (M_select _ _ _ _)). unfold M, conj.
  apply filter_ext_eq. intro y. rewrite <- match_ops_split.
  destruct (isEq key k v y) eqn:E1; destruct (match_ops ops x (key y)) eqn:E2; auto.
  - apply (@isEq_iff Y key k v y) in E1. apply match_ops_enc in E1. congruence.
  - apply match_ops_enc in E2. apply (@isEq_iff Y key k v y) in E2. congruence.
Qed.

(** Multi-run layouts: per-run intervals concatenate to the relation's
    filter (a bag; runs are not globally sorted). *)
Theorem runs_filter {Y} (p : Y -> bool) (Rs : list (list Y)) :
  filter p (concat Rs) = concat (map (filter p) Rs).
Proof.
  induction Rs as [|R Rs IH]; simpl; auto. rewrite filter_app, IH. auto.
Qed.

(* ------------------------------------------------------------------ *)
(** ** 4. Root interval over a full grid: no 1-SM kernel *)

Definition sub {A} (l : list A) (a b : nat) : list A := firstn (b - a) (skipn a l).

Lemma firstn_sub {A} (l : list A) a b :
  a <= b -> firstn a l ++ sub l a b = firstn b l.
Proof.
  unfold sub. revert l b. induction a as [|a IH]; intros l b Hab; simpl.
  - rewrite Nat.sub_0_r. auto.
  - destruct l as [|h t]; simpl.
    + destruct (b - S a); destruct b; simpl; auto.
    + destruct b as [|b]; [lia|]. simpl. f_equal. apply IH. lia.
Qed.

Section Slices.
  Variable G : nat.
  Hypothesis HG : G <> 0.
  Variable m : nat.
  (** Block [b] of [G] takes [ [b*m/G, (b+1)*m/G) ) of the interval. *)
  Definition bnd (b : nat) : nat := b * m / G.

  Lemma bnd_mono b b' : b <= b' -> bnd b <= bnd b'.
  Proof. intro H. unfold bnd. apply Nat.Div0.div_le_mono. apply Nat.mul_le_mono_r. auto. Qed.

  Lemma bnd_G : bnd G = m.
  Proof. unfold bnd. rewrite Nat.mul_comm. apply Nat.div_mul. auto. Qed.

  Lemma bnd_0 : bnd 0 = 0.
  Proof. unfold bnd. simpl. apply Nat.Div0.div_0_l. Qed.

  Lemma slices_prefix {A} (l : list A) g :
    concat (map (fun b => sub l (bnd b) (bnd (S b))) (seq 0 g)) = firstn (bnd g) l.
  Proof.
    induction g as [|g IH].
    - simpl. rewrite bnd_0. auto.
    - rewrite seq_S, map_app, concat_app, IH. simpl. rewrite app_nil_r.
      apply firstn_sub. apply bnd_mono. lia.
  Qed.

  (** Exact cover, in order: the G block slices concatenate to the
      interval, so no row is lost or duplicated. *)
  Theorem slices_cover {A} (l : list A) :
    length l = m ->
    concat (map (fun b => sub l (bnd b) (bnd (S b))) (seq 0 G)) = l.
  Proof.
    intro Hl. rewrite slices_prefix, bnd_G. apply firstn_all2. lia.
  Qed.

  Lemma slice_len {A} (l : list A) b :
    length l = m -> b < G -> length (sub l (bnd b) (bnd (S b))) = bnd (S b) - bnd b.
  Proof.
    intros Hl Hb. unfold sub. rewrite length_firstn, length_skipn.
    assert (bnd (S b) <= m) by (rewrite <- bnd_G; apply bnd_mono; lia).
    lia.
  Qed.

  Lemma bnd_step_lower b : m / G <= bnd (S b) - bnd b.
  Proof.
    unfold bnd. rewrite Nat.mul_succ_l.
    assert (H1 := Nat.Div0.mul_div_le (b * m) G).
    assert (H2 := Nat.Div0.mul_div_le m G).
    assert (b * m / G + m / G <= (b * m + m) / G).
    { apply Nat.div_le_lower_bound; auto. nia. }
    lia.
  Qed.

  Lemma bnd_step_upper b : bnd (S b) - bnd b <= m / G + 1.
  Proof.
    unfold bnd. rewrite Nat.mul_succ_l.
    assert (D1 := Nat.div_mod (b * m) G HG).
    assert (D2 := Nat.div_mod m G HG).
    assert (R1 := Nat.mod_upper_bound (b * m) G HG).
    assert (R2 := Nat.mod_upper_bound m G HG).
    assert ((b * m + m) / G < b * m / G + m / G + 2).
    { apply Nat.Div0.div_lt_upper_bound. nia. }
    lia.
  Qed.

  (** Balance: every block gets [m/G] or [m/G + 1] matching root rows.
      With [m >= G], all [G] blocks (the occupancy-sized grid) have work;
      with [m < G], no block holds more than one row.  The grid never
      depends on [m], so a small interval cannot collapse the launch. *)
  Theorem slice_len_lower {A} (l : list A) b :
    length l = m -> b < G -> m / G <= length (sub l (bnd b) (bnd (S b))).
  Proof. intros Hl Hb. rewrite slice_len by auto. apply bnd_step_lower. Qed.

  Theorem slice_len_upper {A} (l : list A) b :
    length l = m -> b < G -> length (sub l (bnd b) (bnd (S b))) <= m / G + 1.
  Proof. intros Hl Hb. rewrite slice_len by auto. apply bnd_step_upper. Qed.
End Slices.

(** Counterexample for inline-only roots: a run sorted by (c0, id) whose
    leading constant c0 = 1 matches rows 0..3.  Scan tiling with 2 tiles
    of 4 rows puts all 4 matches in tile 0 and none in tile 1; balanced
    interval slicing gives 2 and 2. *)
Definition run8 : list (list nat) :=
  [[1;0];[1;1];[1;2];[1;3];[2;4];[2;5];[3;6];[4;7]].
Definition is_c0_1 (y : list nat) : bool := Nat.eqb (hd 0 y) 1.

Example scan_tiles_cluster :
  map (fun t => length (filter is_c0_1 (sub run8 (4 * t) (4 * S t)))) [0; 1] = [4; 0]
  /\ map (fun b => length (sub (filter is_c0_1 run8) (bnd 2 4 b) (bnd 2 4 (S b)))) [0; 1]
     = [2; 2].
Proof. split; reflexivity. Qed.
