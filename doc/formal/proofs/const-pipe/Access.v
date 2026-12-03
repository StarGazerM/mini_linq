(** * Prefix-exact accesses read only matching rows

    An access to a sorted run [S] binds operands [ops] in layout order: each is
    a constant, a captured value ([Const]) or a value of the parent row
    ([Stream]); a repeated variable is a [Stream] operand naming the column
    that bound it.  The generated code searches the interval of [enc ops x]
    and reads every row in it ([encode_prefix] + [interval], then the
    expansion loop over [lo, hi)).

    Invariant PREFIX-EXACT: every bound equality of the access is one of the
    [ops], i.e. the bound set is the leading prefix of the layout.  Under it:
    - [reads_exact]: the rows read are exactly the rows satisfying all bound
      equalities; no read fails a constant, capture or join equality;
    - [reads_runs]: the same over a multi-run layout, run by run.
    Without it:
    - [unbound_leading_reads_all]: an access whose leading field is unbound
      reads the whole relation per lookup, and [prefix_needed] gives instances
      where all n rows are read and none matches (the "full scan on a
      constant" defect). *)

From Stdlib Require Import List Arith Lia Bool Sorting.Sorted.
From CP Require Import ConstPipe.
Import ListNotations.

Definition reads {Y} (key : Y -> list nat) (ops : list operand) (x : list nat)
  (S : list Y) : list Y :=
  firstn (length (filter (isEq key (length ops) (enc ops x)) S))
         (skipn (length (filter (isLt key (length ops) (enc ops x)) S)) S).

Theorem reads_exact {Y} (key : Y -> list nat) ops x (S : list Y) :
  StronglySorted (le_key key) S ->
  reads key ops x S = filter (fun y => match_ops ops x (key y)) S.
Proof.
  intro HS. unfold reads.
  rewrite (@interval_is_filter Y key (length ops) (enc ops x) S HS).
  apply filter_ext_eq. intro y.
  destruct (isEq key (length ops) (enc ops x) y) eqn:E1;
    destruct (match_ops ops x (key y)) eqn:E2; auto.
  - apply (@isEq_iff Y key (length ops) (enc ops x) y) in E1.
    apply match_ops_enc in E1. congruence.
  - apply match_ops_enc in E2.
    apply (@isEq_iff Y key (length ops) (enc ops x) y) in E2. congruence.
Qed.

(** No read fails a bound equality. *)
Corollary read_rows_match {Y} (key : Y -> list nat) ops x (S : list Y) y :
  StronglySorted (le_key key) S ->
  In y (reads key ops x S) -> match_ops ops x (key y) = true.
Proof.
  intros HS Hy. rewrite (reads_exact key ops x S HS) in Hy.
  apply filter_In in Hy. tauto.
Qed.

(** The read count is the match count. *)
Corollary read_count {Y} (key : Y -> list nat) ops x (S : list Y) :
  StronglySorted (le_key key) S ->
  length (reads key ops x S) = length (filter (fun y => match_ops ops x (key y)) S).
Proof. intro HS. rewrite (reads_exact key ops x S HS). reflexivity. Qed.

(** Multi-run layouts: one interval per run; together exactly the matches. *)
Theorem reads_runs {Y} (key : Y -> list nat) ops x (Rs : list (list Y)) :
  Forall (StronglySorted (le_key key)) Rs ->
  concat (map (reads key ops x) Rs)
  = filter (fun y => match_ops ops x (key y)) (concat Rs).
Proof.
  intro H. rewrite runs_filter. f_equal.
  induction H as [|R Rs HR HRs IH]; simpl; auto.
  rewrite (reads_exact key ops x R HR), IH. reflexivity.
Qed.

(** An access with no leading bound field searches the empty prefix and
    reads every row, whatever equalities follow. *)
Theorem unbound_leading_reads_all {Y} (key : Y -> list nat) x (S : list Y) :
  reads key [] x S = S.
Proof.
  unfold reads. simpl length. unfold enc. simpl map.
  rewrite (filter_all (isEq key 0 []) S)
    by (intros y _; apply (proj2 (@isEq_iff Y key 0 [] y)); reflexivity).
  rewrite (filter_none (isLt key 0 []) S)
    by (intros y _; unfold isLt, c3; simpl; reflexivity).
  simpl. apply firstn_all.
Qed.

(** Necessity of PREFIX-EXACT: rows [[i; 1]]; the access binds field 1 to 0
    (a constant), but field 0 leads the layout and is unbound.  It reads all n
    rows and none matches. *)
Definition rows_n (n : nat) : list (list nat) := map (fun i => [i; 1]) (seq 0 n).

Lemma length_seq'' s n : length (seq s n) = n.
Proof. revert s. induction n; simpl; auto. Qed.

Theorem prefix_needed n :
  length (reads (fun y => y) [] [] (rows_n n)) = n /\
  filter (fun y => Nat.eqb (nth 1 y 0) 0) (rows_n n) = [].
Proof.
  split.
  - rewrite unbound_leading_reads_all. unfold rows_n.
    rewrite length_map, length_seq''. reflexivity.
  - apply filter_none. intros y Hy. unfold rows_n in Hy.
    apply in_map_iff in Hy as [i [<- _]]. reflexivity.
Qed.
