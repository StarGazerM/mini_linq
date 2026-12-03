(** * A concrete host: integer/boolean/string values and a small Rust expression fragment

    This file instantiates [Premises.Host] so the interpreters can run.  It is
    the trusted *specification* of the opaque Rust the corpus uses; it is not
    a semantics of Rust.  Values are mathematical integers, booleans, strings
    and characters.

    Rust fragment (integer, boolean, string and character literals,
    arithmetic, comparison, boolean connectives, [let] blocks and the finite
    iterables the fuzz corpus prints):
    - [/] and [%] are Rust's truncating [Z.quot]/[Z.rem]; division by zero is a
      panic, i.e. [None] (outside the totality premise).
    - Integer overflow is NOT modelled: arithmetic is exact in [Z].  It agrees
      with Rust exactly when the Rust evaluation does not overflow (overflow
      panics in debug builds, which the totality premise excludes, and wraps in
      release builds, which this model does not reproduce).
    - [!] on an integer is bitwise complement ([Z.lnot]), on a bool negation.
    - [&&] and [||] short-circuit, as in Rust.
    - A string ([&str]/[String]) is its UTF-8 bytes; a [char] is the UTF-8
      encoding of its scalar value.  Both compare as Rust does: [Ord for str]
      is the lexicographic order of the bytes, and the byte order of UTF-8
      encodings is the order of the scalar values ([Ord for char]).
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
    - A code-domain capture [domain k : T in [id] (D) = f(t)]
      ([PDomain k D f t]) is realised as
      [::cq_storage::domain::f(&(D), &(t))] (ir_cq.tex:205-207): a call on
      the host's code domain [D].  The host supplies its value: the payload
      reads the reserved host name [dslot k] (a name no Rust identifier can
      spell, so no capture or parameter of the program binds it).  What that
      value must be is the codec premise of [Domain.v]: the code [f(t)] of a
      lawful codec; the theorems quantify over the host, hence over the codec.
    - Premise StoredCoefficient (representation of [cq_load::Date] and
      [cq_load::Decimal<S>]): a value of either type is the integer it stores,
      [VInt] of the signed epoch-day count ([Date(i32)],
      io/cq-load/src/scalar.rs:277-279) or of the scaled coefficient
      [value·10^S] ([Decimal<S>(i64)], scalar.rs:71-76).  Their derived [Ord]
      is the integer's (scalar.rs:74, 278).  Under this premise the accessors
      [e.days_since_epoch()] (scalar.rs:287-289, returns [self.0]) and
      [e.scaled()] (scalar.rs:87-89, returns [self.0]) denote [e]; the reading
      ([Raw.lower_expr], [stored_coefficient_method]) and the encoder
      (certify.rs [rexpr]) map them to their receiver.  The premise is about
      the Rust host values a run supplies (stored columns, parameters), not a
      Rocq fact: it is listed in certify/README.md's trusted table, and every
      theorem about a payload that contains one of these accessors holds of
      the Rust run only under it.

    Proved here: the Leibniz and Order premises for [value]
    ([concrete_host]) and free-variable preservation
    ([concrete_free_variable_preservation]).  Totality is NOT a theorem of this
    host (division by zero fails); the interpreter reports [None] instead. *)

From Stdlib Require Import List String Ascii Bool ZArith NArith Lia Permutation.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational.

Open Scope Z_scope.

Inductive value : Type :=
| VInt (z : Z)
| VBool (b : bool)
| VNone
| VSome (v : value)
| VStr (s : string)
| VChar (s : string).

(** ** Byte strings in lexicographic order ([Ord for str]) *)

Fixpoint str_leb (a b : string) : bool :=
  match a, b with
  | EmptyString, _ => true
  | String _ _, EmptyString => false
  | String c a', String d b' =>
      if Ascii.eqb c d then str_leb a' b' else N.leb (N_of_ascii c) (N_of_ascii d)
  end.

Lemma ascii_N_inj c d : N_of_ascii c = N_of_ascii d -> c = d.
Proof. intros E. rewrite <- (ascii_N_embedding c), <- (ascii_N_embedding d), E. reflexivity. Qed.

Lemma str_leb_refl a : str_leb a a = true.
Proof. induction a as [|c a IH]; simpl; auto. rewrite Ascii.eqb_refl. exact IH. Qed.

Lemma str_leb_antisym a b : str_leb a b = true -> str_leb b a = true -> a = b.
Proof.
  revert b. induction a as [|c a IH]; intros [|d b]; simpl; auto; try discriminate.
  rewrite (Ascii.eqb_sym d c). destruct (Ascii.eqb c d) eqn:E.
  - apply Ascii.eqb_eq in E. subst. intros A B. f_equal. auto.
  - intros A B. apply N.leb_le in A, B. apply Ascii.eqb_neq in E. exfalso. apply E.
    apply ascii_N_inj. lia.
Qed.

Lemma str_leb_total a b : str_leb a b = true \/ str_leb b a = true.
Proof.
  revert b. induction a as [|c a IH]; intros [|d b]; simpl; auto.
  rewrite (Ascii.eqb_sym d c). destruct (Ascii.eqb c d); auto.
  rewrite !N.leb_le. lia.
Qed.

Lemma str_leb_trans a b c : str_leb a b = true -> str_leb b c = true -> str_leb a c = true.
Proof.
  revert b c. induction a as [|x a IH]; intros [|y b] [|z c]; simpl; auto; try discriminate.
  destruct (Ascii.eqb x y) eqn:Exy, (Ascii.eqb y z) eqn:Eyz.
  - apply Ascii.eqb_eq in Exy, Eyz. subst. rewrite Ascii.eqb_refl. apply IH.
  - apply Ascii.eqb_eq in Exy. subst. rewrite Eyz. auto.
  - apply Ascii.eqb_eq in Eyz. subst. rewrite Exy. auto.
  - intros A B. apply N.leb_le in A, B. destruct (Ascii.eqb x z) eqn:Exz.
    + apply Ascii.eqb_eq in Exz. subst. apply Ascii.eqb_neq in Exy. exfalso. apply Exy.
      apply ascii_N_inj. lia.
    + apply N.leb_le. lia.
Qed.

Fixpoint value_eqb (a b : value) : bool :=
  match a, b with
  | VInt x, VInt y => Z.eqb x y
  | VBool x, VBool y => Bool.eqb x y
  | VNone, VNone => true
  | VSome x, VSome y => value_eqb x y
  | VStr x, VStr y | VChar x, VChar y => String.eqb x y
  | _, _ => false
  end.

(** Integers, then booleans, then options, then strings, then characters;
    integers by [Z.leb]; [false <= true]; [VNone] before [VSome], [VSome] by
    its content; strings and characters by their bytes.  Values of different
    kinds are never compared by well-typed Rust; their relative order only
    makes the order total. *)
Definition value_rank (a : value) : Z :=
  match a with VInt _ => 0 | VBool _ => 1 | VNone => 2 | VSome _ => 3 | VStr _ => 4 | VChar _ => 5 end.

Fixpoint value_leb (a b : value) : bool :=
  match a, b with
  | VInt x, VInt y => Z.leb x y
  | VBool x, VBool y => implb x y
  | VNone, VNone => true
  | VSome x, VSome y => value_leb x y
  | VStr x, VStr y | VChar x, VChar y => str_leb x y
  | _, _ => Z.leb (value_rank a) (value_rank b)
  end.

Lemma value_eqb_spec a b : value_eqb a b = true <-> a = b.
Proof.
  revert b. induction a as [x|x| |x IH|x|x]; intros [y|y| |y|y|y]; simpl;
    try (split; [discriminate|intros E; inversion E]).
  - rewrite Z.eqb_eq. split; [intros ->; auto|intros E; inversion E; auto].
  - rewrite eqb_true_iff. split; [intros ->; auto|intros E; inversion E; auto].
  - split; auto.
  - rewrite IH. split; [intros ->; auto|intros E; inversion E; auto].
  - rewrite String.eqb_eq. split; [intros ->; auto|intros E; inversion E; auto].
  - rewrite String.eqb_eq. split; [intros ->; auto|intros E; inversion E; auto].
Qed.

Lemma value_leb_refl a : value_leb a a = true.
Proof. induction a as [x|[]| |x IH|x|x]; simpl; auto; try apply Z.leb_refl; apply str_leb_refl. Qed.

Lemma value_leb_trans a b c : value_leb a b = true -> value_leb b c = true -> value_leb a c = true.
Proof.
  revert b c. induction a as [x|x| |x IH|x|x]; intros [y|y| |y|y|y] [z|z| |z|z|z]; simpl; auto;
    try discriminate; rewrite ?Z.leb_le; try lia.
  - destruct x, y, z; auto.
  - apply IH.
  - apply str_leb_trans.
  - apply str_leb_trans.
Qed.

Lemma value_leb_antisym a b : value_leb a b = true -> value_leb b a = true -> a = b.
Proof.
  revert b. induction a as [x|x| |x IH|x|x]; intros [y|y| |y|y|y]; simpl; auto; try discriminate;
    rewrite ?Z.leb_le; try lia.
  - intros. f_equal. lia.
  - destruct x, y; auto; discriminate.
  - intros A B. f_equal. auto.
  - intros A B. f_equal. apply str_leb_antisym; auto.
  - intros A B. f_equal. apply str_leb_antisym; auto.
Qed.

Lemma value_leb_total a b : value_leb a b = true \/ value_leb b a = true.
Proof.
  revert b. induction a as [x|x| |x IH|x|x]; intros [y|y| |y|y|y]; simpl; auto; rewrite ?Z.leb_le; try lia.
  - destruct x, y; auto.
  - apply str_leb_total.
  - apply str_leb_total.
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
  - destruct x as [za| | | | |], y as [zb| | | | |]; auto.
    destruct (value_sum l) as [[zc| | | | |]|]; auto. f_equal. f_equal. lia.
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
| RStr (s : string)
| RChar (s : string)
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

(** One opaque Rust payload: an expression ([let], [if], closed operand),
    an iterable ([for]), or the realisation of a code-domain capture
    [domain k : T in [id] (D) = f(t)]: the capture binder [k], the domain
    [D] (its key, [Domain.v]), the function [f] and the operand [t]. *)
Inductive payload : Type :=
| PScalar (e : rexpr)
| PIter (g : rgen)
| PDomain (k d : string) (f : dfun) (t : payload).

(** The reserved host name of the code of domain capture [k]: a space never
    occurs in a Rust identifier. *)
Definition dslot (k : string) : string := String.append "domain " k.

(** The accessors that denote their receiver under premise StoredCoefficient
    (header): exactly the method names [days_since_epoch] ([cq_load::Date])
    and [scaled] ([cq_load::Decimal<S>]), with no arguments. *)
Definition stored_coefficient_method (m : string) : bool :=
  String.eqb m "days_since_epoch" || String.eqb m "scaled".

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
  let by_leb := fun (leb : bool) (geb : bool) (eq : bool) =>
    Some (match c with
          | CEq => eq | CNe => negb eq
          | CLt => leb && negb eq | CLe => leb
          | CGt => geb && negb eq | CGe => geb
          end) in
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
  | VStr x, VStr y | VChar x, VChar y => by_leb (str_leb x y) (str_leb y x) (String.eqb x y)
  | _, _ => None
  end.

Fixpoint eval_r (s : string -> option value) (e : rexpr) : option value :=
  match e with
  | RVar x => s x
  | RInt z => Some (VInt z)
  | RBool b => Some (VBool b)
  | RStr t => Some (VStr t)
  | RChar t => Some (VChar t)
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
  | RInt _ | RBool _ | RStr _ | RChar _ => []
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
  match p with PScalar e => eval_r s e | PIter _ => None | PDomain k _ _ _ => s (dslot k) end.

Definition host_test (p : payload) (s : string -> option value) : option bool :=
  match p with
  | PScalar e => match eval_r s e with Some (VBool b) => Some b | _ => None end
  | PIter _ => None
  | PDomain k _ _ _ => match s (dslot k) with Some (VBool b) => Some b | _ => None end
  end.

Definition host_iter (p : payload) (s : string -> option value) : option (list value) :=
  match p with PIter g => eval_g s g | PScalar _ | PDomain _ _ _ _ => None end.

Definition host_fv (p : payload) : list string :=
  match p with PScalar e => fv_r e | PIter g => fv_g g | PDomain k _ _ _ => [dslot k] end.

(** A literal's Rust spelling, as the token text reads it back ([-5] is
    [-] applied to [5]); [None] for a value with no literal. *)
Definition value_literal (v : value) : option payload :=
  match v with
  | VInt z => Some (PScalar (if Z.ltb z 0 then RNeg (RInt (- z)) else RInt z))
  | VBool b => Some (PScalar (RBool b))
  | VStr s => Some (PScalar (RStr s))
  | VChar s => Some (PScalar (RChar s))
  | VNone | VSome _ => None
  end.

Lemma value_literal_value v e s : value_literal v = Some e -> host_value e s = Some v.
Proof.
  destruct v as [z|b| | |x|x]; simpl; intros E; inversion E; subst; simpl; auto.
  destruct (Z.ltb z 0); simpl; [|reflexivity]. f_equal. f_equal. lia.
Qed.

Lemma value_literal_fv v e : value_literal v = Some e -> host_fv e = [].
Proof.
  destruct v as [z|b| | |x|x]; simpl; intros E; inversion E; subst; simpl; auto.
  destruct (Z.ltb z 0); reflexivity.
Qed.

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
  induction e as [x|z|b|s|s|e IH|e IH|op l IHl r IHr|c l IHl r IHr|l IHl r IHr|l IHl r IHr|x e IHe b IHb];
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
  intros [e|g|k d f t] s1 s2 Ha; simpl in *; unfold host_value, host_test, host_iter.
  - rewrite (eval_r_fv e s1 s2 Ha). auto.
  - rewrite (eval_g_fv g s1 s2 Ha). auto.
  - rewrite (Ha (dslot k) (or_introl eq_refl)). auto.
Qed.
