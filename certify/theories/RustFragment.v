(** * A concrete host: integer/boolean values and a small Rust expression fragment

    This file instantiates [Premises.Host] so the interpreters can run.  It is
    the trusted *specification* of the opaque Rust the corpus uses; it is not
    a semantics of Rust.  Values are mathematical integers and booleans.

    Rust fragment (integer literals, arithmetic, comparison, boolean
    connectives, [let] blocks and the finite iterables the fuzz corpus prints):
    - [/] and [%] are Rust's truncating [Z.quot]/[Z.rem]; division by zero is a
      panic, i.e. [None] (outside the totality premise).
    - Integer overflow is NOT modelled: arithmetic is exact in [Z].  It agrees
      with Rust exactly when the Rust evaluation does not overflow (overflow
      panics in debug builds, which the totality premise excludes, and wraps in
      release builds, which this model does not reproduce).
    - [!] on an integer is bitwise complement ([Z.lnot]), on a bool negation.
    - [&&] and [||] short-circuit, as in Rust.
    - A generator denotes the finite list of yielded values; order and
      duplicates are unobservable downstream (denotation.tex:74-75).
    - Group folds: [count()] is [VInt] of the number of distinct valuations;
      [sum] adds integers exactly from [0] ([T::default()],
      passes/cq-physical-realization/src/operators.rs:46-49, 101); [min]/[max]
      are [Option<T>] values, [VNone] or [VSome v].  As for [+] above, an
      overflowing sum is not modelled: Rust's [+=] panics in debug builds
      (outside the totality premise) and wraps in release builds; wrapping
      addition is associative and commutative, so the release result equals
      the exact sum whenever the exact sum fits the type.  Option values are
      ordered [VNone] before [VSome], [VSome] by its content (Rust's
      [Ord for Option]).

    Proved here: the Leibniz and Order premises for [value]
    ([concrete_host]) and free-variable preservation
    ([concrete_free_variable_preservation]).  Totality is NOT a theorem of this
    host (division by zero fails); the interpreter reports [None] instead. *)

From Stdlib Require Import List String Bool ZArith Lia Permutation.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational.

Open Scope Z_scope.

Inductive value : Type :=
| VInt (z : Z)
| VBool (b : bool)
| VNone
| VSome (v : value).

Fixpoint value_eqb (a b : value) : bool :=
  match a, b with
  | VInt x, VInt y => Z.eqb x y
  | VBool x, VBool y => Bool.eqb x y
  | VNone, VNone => true
  | VSome x, VSome y => value_eqb x y
  | _, _ => false
  end.

(** Integers, then booleans, then options; integers by [Z.leb]; [false <=
    true]; [VNone] before [VSome], [VSome] by its content. *)
Definition value_rank (a : value) : Z :=
  match a with VInt _ => 0 | VBool _ => 1 | VNone => 2 | VSome _ => 3 end.

Fixpoint value_leb (a b : value) : bool :=
  match a, b with
  | VInt x, VInt y => Z.leb x y
  | VBool x, VBool y => implb x y
  | VNone, VNone => true
  | VSome x, VSome y => value_leb x y
  | _, _ => Z.leb (value_rank a) (value_rank b)
  end.

Lemma value_eqb_spec a b : value_eqb a b = true <-> a = b.
Proof.
  revert b. induction a as [x|x| |x IH]; intros [y|y| |y]; simpl;
    try (split; [discriminate|intros E; inversion E]).
  - rewrite Z.eqb_eq. split; [intros ->; auto|intros E; inversion E; auto].
  - rewrite eqb_true_iff. split; [intros ->; auto|intros E; inversion E; auto].
  - split; auto.
  - rewrite IH. split; [intros ->; auto|intros E; inversion E; auto].
Qed.

Lemma value_leb_refl a : value_leb a a = true.
Proof. induction a as [x|[]| |x IH]; simpl; auto. apply Z.leb_refl. Qed.

Lemma value_leb_trans a b c : value_leb a b = true -> value_leb b c = true -> value_leb a c = true.
Proof.
  revert b c. induction a as [x|x| |x IH]; intros [y|y| |y] [z|z| |z]; simpl; auto;
    try discriminate; rewrite ?Z.leb_le; try lia.
  - destruct x, y, z; auto.
  - apply IH.
Qed.

Lemma value_leb_antisym a b : value_leb a b = true -> value_leb b a = true -> a = b.
Proof.
  revert b. induction a as [x|x| |x IH]; intros [y|y| |y]; simpl; auto; try discriminate;
    rewrite ?Z.leb_le; try lia.
  - intros. f_equal. lia.
  - destruct x, y; auto; discriminate.
  - intros A B. f_equal. auto.
Qed.

Lemma value_leb_total a b : value_leb a b = true \/ value_leb b a = true.
Proof.
  revert b. induction a as [x|x| |x IH]; intros [y|y| |y]; simpl; auto; rewrite ?Z.leb_le; try lia.
  destruct x, y; auto.
Qed.

(** [sum]: exact integer addition from [0]; a non-integer is outside the
    column type ([None]). *)
Fixpoint value_sum (vs : list value) : option value :=
  match vs with
  | [] => Some (VInt 0)
  | VInt a :: vs' => match value_sum vs' with Some (VInt b) => Some (VInt (a + b)) | _ => None end
  | _ :: _ => None
  end.

Lemma value_sum_perm l1 l2 : Permutation l1 l2 -> value_sum l1 = value_sum l2.
Proof.
  induction 1 as [|x l1 l2 _ IH|x y l|l1 l2 l3 _ IH1 _ IH2]; simpl; auto.
  - rewrite IH. reflexivity.
  - destruct x as [za| | |], y as [zb| | |]; auto.
    destruct (value_sum l) as [[zc| | |]|]; auto. f_equal. f_equal. lia.
  - congruence.
Qed.

Definition value_option (o : option value) : value :=
  match o with Some v => VSome v | None => VNone end.

Inductive arith : Type := Add | Sub | Mul | Div | Rem.

(** Scalar Rust expressions. *)
Inductive rexpr : Type :=
| RVar (x : string)
| RInt (z : Z)
| RBool (b : bool)
| RNeg (e : rexpr)
| RNot (e : rexpr)
| RArith (op : arith) (l r : rexpr)
| RCmp (c : comparison) (l r : rexpr)
| RAnd (l r : rexpr)
| ROr (l r : rexpr)
| RLet (x : string) (e body : rexpr).

(** Finite iterables: [lo..hi] / [lo..=hi], [vec![..]] (and the empty
    iterator), a block [{ let x = e; g }], and [g.map(|x| body)]. *)
Inductive rgen : Type :=
| GRange (lo hi : rexpr) (inclusive : bool)
| GVec (es : list rexpr)
| GLet (x : string) (e : rexpr) (g : rgen)
| GMap (x : option string) (g : rgen) (body : rexpr).

(** One opaque Rust payload: an expression ([let], [if], closed operand)
    or an iterable ([for]). *)
Inductive payload : Type :=
| PScalar (e : rexpr)
| PIter (g : rgen).

Definition extend (s : string -> option value) (x : string) (v : value) : string -> option value :=
  fun y => if String.eqb y x then Some v else s y.

Definition arith_eval (op : arith) (a b : Z) : option Z :=
  match op with
  | Add => Some (a + b)
  | Sub => Some (a - b)
  | Mul => Some (a * b)
  | Div => if Z.eqb b 0 then None else Some (Z.quot a b)
  | Rem => if Z.eqb b 0 then None else Some (Z.rem a b)
  end.

Definition cmp_value (c : comparison) (a b : value) : option bool :=
  match a, b with
  | VInt x, VInt y =>
      Some (match c with
            | CEq => Z.eqb x y | CNe => negb (Z.eqb x y)
            | CLt => Z.ltb x y | CLe => Z.leb x y
            | CGt => Z.ltb y x | CGe => Z.leb y x
            end)
  | VBool x, VBool y =>
      Some (match c with
            | CEq => Bool.eqb x y | CNe => negb (Bool.eqb x y)
            | CLt => negb x && y | CLe => implb x y
            | CGt => x && negb y | CGe => implb y x
            end)
  | _, _ => None
  end.

Fixpoint eval_r (s : string -> option value) (e : rexpr) : option value :=
  match e with
  | RVar x => s x
  | RInt z => Some (VInt z)
  | RBool b => Some (VBool b)
  | RNeg e => match eval_r s e with Some (VInt z) => Some (VInt (- z)) | _ => None end
  | RNot e =>
      match eval_r s e with
      | Some (VInt z) => Some (VInt (Z.lnot z))
      | Some (VBool b) => Some (VBool (negb b))
      | _ => None
      end
  | RArith op l r =>
      match eval_r s l, eval_r s r with
      | Some (VInt a), Some (VInt b) => option_map VInt (arith_eval op a b)
      | _, _ => None
      end
  | RCmp c l r =>
      a <- eval_r s l ;; b <- eval_r s r ;; option_map VBool (cmp_value c a b)
  | RAnd l r =>
      match eval_r s l with
      | Some (VBool false) => Some (VBool false)
      | Some (VBool true) => match eval_r s r with Some (VBool b) => Some (VBool b) | _ => None end
      | _ => None
      end
  | ROr l r =>
      match eval_r s l with
      | Some (VBool true) => Some (VBool true)
      | Some (VBool false) => match eval_r s r with Some (VBool b) => Some (VBool b) | _ => None end
      | _ => None
      end
  | RLet x e body => v <- eval_r s e ;; eval_r (extend s x v) body
  end.

Fixpoint zrange (a : Z) (n : nat) : list Z :=
  match n with
  | O => []
  | S n' => a :: zrange (a + 1) n'
  end.

Fixpoint eval_g (s : string -> option value) (g : rgen) : option (list value) :=
  match g with
  | GRange lo hi inclusive =>
      match eval_r s lo, eval_r s hi with
      | Some (VInt a), Some (VInt b) =>
          let n := if inclusive then b - a + 1 else b - a in
          Some (map VInt (zrange a (Z.to_nat n)))
      | _, _ => None
      end
  | GVec es => mapM (eval_r s) es
  | GLet x e g => v <- eval_r s e ;; eval_g (extend s x v) g
  | GMap x g body =>
      vs <- eval_g s g ;;
      mapM (fun v => eval_r (match x with Some x => extend s x v | None => s end) body) vs
  end.

Definition remove_name (x : string) (l : list string) : list string :=
  filter (fun y => negb (String.eqb y x)) l.

Fixpoint fv_r (e : rexpr) : list string :=
  match e with
  | RVar x => [x]
  | RInt _ | RBool _ => []
  | RNeg e | RNot e => fv_r e
  | RArith _ l r | RCmp _ l r | RAnd l r | ROr l r => fv_r l ++ fv_r r
  | RLet x e body => fv_r e ++ remove_name x (fv_r body)
  end.

Fixpoint fv_g (g : rgen) : list string :=
  match g with
  | GRange lo hi _ => fv_r lo ++ fv_r hi
  | GVec es => flat_map fv_r es
  | GLet x e g => fv_r e ++ remove_name x (fv_g g)
  | GMap x g body =>
      fv_g g ++ match x with Some x => remove_name x (fv_r body) | None => fv_r body end
  end.

Definition host_value (p : payload) (s : string -> option value) : option value :=
  match p with PScalar e => eval_r s e | PIter _ => None end.

Definition host_test (p : payload) (s : string -> option value) : option bool :=
  match p with
  | PScalar e => match eval_r s e with Some (VBool b) => Some b | _ => None end
  | PIter _ => None
  end.

Definition host_iter (p : payload) (s : string -> option value) : option (list value) :=
  match p with PIter g => eval_g s g | PScalar _ => None end.

Definition host_fv (p : payload) : list string :=
  match p with PScalar e => fv_r e | PIter g => fv_g g end.

Definition concrete_host : Host value payload := {|
  v_eqb := value_eqb;
  v_eqb_spec := value_eqb_spec;
  v_leb := value_leb;
  v_leb_refl := value_leb_refl;
  v_leb_trans := value_leb_trans;
  v_leb_antisym := value_leb_antisym;
  v_leb_total := value_leb_total;
  rust_value := host_value;
  rust_test := host_test;
  rust_iter := host_iter;
  rust_fv := host_fv;
  v_count := fun n => VInt (Z.of_nat n);
  v_sum := value_sum;
  v_sum_perm := value_sum_perm;
  v_option := value_option;
|}.

(** ** Free-variable preservation for the fragment *)

Lemma agree_app_l xs ys (s1 s2 : string -> option value) :
  agree_on (xs ++ ys) s1 s2 -> agree_on xs s1 s2.
Proof. intros Ha x Hx. apply Ha. apply in_or_app. auto. Qed.

Lemma agree_app_r xs ys (s1 s2 : string -> option value) :
  agree_on (xs ++ ys) s1 s2 -> agree_on ys s1 s2.
Proof. intros Ha x Hx. apply Ha. apply in_or_app. auto. Qed.

Lemma agree_extend x v xs (s1 s2 : string -> option value) :
  agree_on (remove_name x xs) s1 s2 -> agree_on xs (extend s1 x v) (extend s2 x v).
Proof.
  intros Ha y Hy. unfold extend. destruct (String.eqb y x) eqn:E; auto.
  apply Ha. unfold remove_name. apply filter_In. rewrite E. auto.
Qed.

Lemma eval_r_fv e : forall s1 s2, agree_on (fv_r e) s1 s2 -> eval_r s1 e = eval_r s2 e.
Proof.
  induction e as [x|z|b|e IH|e IH|op l IHl r IHr|c l IHl r IHr|l IHl r IHr|l IHl r IHr|x e IHe b IHb];
    intros s1 s2 Ha; simpl in *; auto.
  - apply Ha. simpl. auto.
  - rewrite (IH s1 s2 Ha). reflexivity.
  - rewrite (IH s1 s2 Ha). reflexivity.
  - rewrite (IHl s1 s2 (agree_app_l _ _ _ _ Ha)), (IHr s1 s2 (agree_app_r _ _ _ _ Ha)). reflexivity.
  - rewrite (IHl s1 s2 (agree_app_l _ _ _ _ Ha)), (IHr s1 s2 (agree_app_r _ _ _ _ Ha)). reflexivity.
  - rewrite (IHl s1 s2 (agree_app_l _ _ _ _ Ha)), (IHr s1 s2 (agree_app_r _ _ _ _ Ha)). reflexivity.
  - rewrite (IHl s1 s2 (agree_app_l _ _ _ _ Ha)), (IHr s1 s2 (agree_app_r _ _ _ _ Ha)). reflexivity.
  - rewrite (IHe s1 s2 (agree_app_l _ _ _ _ Ha)). destruct (eval_r s2 e); simpl; auto.
    apply IHb. apply agree_extend. exact (agree_app_r _ _ _ _ Ha).
Qed.

Lemma mapM_eval_r_fv es s1 s2 :
  agree_on (flat_map fv_r es) s1 s2 -> mapM (eval_r s1) es = mapM (eval_r s2) es.
Proof.
  induction es as [|e es IH]; simpl; intros Ha; auto.
  rewrite (eval_r_fv e s1 s2 (agree_app_l _ _ _ _ Ha)), (IH (agree_app_r _ _ _ _ Ha)).
  reflexivity.
Qed.

Lemma eval_g_fv g : forall s1 s2, agree_on (fv_g g) s1 s2 -> eval_g s1 g = eval_g s2 g.
Proof.
  induction g as [lo hi inc|es|x e g IH|x g IH body]; intros s1 s2 Ha; simpl in *.
  - rewrite (eval_r_fv lo s1 s2 (agree_app_l _ _ _ _ Ha)), (eval_r_fv hi s1 s2 (agree_app_r _ _ _ _ Ha)).
    reflexivity.
  - apply mapM_eval_r_fv. exact Ha.
  - rewrite (eval_r_fv e s1 s2 (agree_app_l _ _ _ _ Ha)). destruct (eval_r s2 e); simpl; auto.
    apply IH. apply agree_extend. exact (agree_app_r _ _ _ _ Ha).
  - rewrite (IH s1 s2 (agree_app_l _ _ _ _ Ha)). destruct (eval_g s2 g) as [vs|]; simpl; auto.
    apply agree_app_r in Ha. clear IH.
    induction vs as [|v vs IHvs]; simpl; auto.
    assert (E : eval_r (match x with Some x => extend s1 x v | None => s1 end) body =
                eval_r (match x with Some x => extend s2 x v | None => s2 end) body).
    { apply eval_r_fv. destruct x; [apply agree_extend|]; exact Ha. }
    rewrite E, IHvs. reflexivity.
Qed.

Theorem concrete_free_variable_preservation : FreeVariablePreservation concrete_host.
Proof.
  intros [e|g] s1 s2 Ha; simpl in *; unfold host_value, host_test, host_iter.
  - rewrite (eval_r_fv e s1 s2 Ha). auto.
  - rewrite (eval_g_fv g s1 s2 Ha). auto.
Qed.
