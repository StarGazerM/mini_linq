(** * Shared relational syntax: terms, `where` predicates, identities, captures

    Mirrors the shared Rust syntax in [languages/cq-syntax]:
    - [term]        = [cq_syntax::constraint::Term] (constraint.rs:313-317):
                      a query variable, a literal, or a closed Rust operand
                      evaluated once on the host ([@(e)]).
    - [comparison]  = [Comparison] (constraint.rs:391-398).
    - [constraint]  = [Constraint] (constraint.rs:453-469): [Compare],
                      inclusive [Between], literal membership [In] (here
                      [Member]), and [Or] of conjunctions.  The tex grammar
                      (ir_cq.tex:122-125) has half-open ranges and [&&]/[||];
                      the Rust parser lowers [x in a..b] to [Or [[x >= a; x < b]]]
                      and [P && Q] to a one-branch [Or] (constraint.rs:119-142,
                      196-214), so this syntax covers the tex grammar.
    - [equality]    = [cq_syntax::Equality] (equality.rs:7-33), the
                      normalisation identity [x = y] / [x = literal].
    - [capture]     = [cq_syntax::Capture::{Let, Guard}] (capture.rs:141-145).
                      An A-Domain capture [Capture::Domain] is a [CapLet]
                      whose payload is the host's code ([RustFragment.PDomain]);
                      [dfun] is its [DomainFunction] (exact, lower, upper;
                      ir_cq.tex:205-207).

    The denotations follow denotation.tex:40-57: [v_h(t, rho)] is [term_value],
    [=_R] and [<=_R] are the host's representation equality and order. *)

From Stdlib Require Import List String Bool.
Import ListNotations.
From MiniLinq Require Import Premises Rows.

Inductive term (V Rust : Type) : Type :=
| TVar (x : string)
| TLit (v : V)
| TClosed (e : Rust).
Arguments TVar {V Rust} x.
Arguments TLit {V Rust} v.
Arguments TClosed {V Rust} e.

Inductive comparison : Type := CEq | CNe | CLt | CLe | CGt | CGe.

Inductive constraint (V Rust : Type) : Type :=
| Compare (l : term V Rust) (c : comparison) (r : term V Rust)
| Between (t lo hi : term V Rust)
| Member (t : term V Rust) (literals : list V)
| Or (branches : list (list (constraint V Rust))).
Arguments Compare {V Rust} l c r.
Arguments Between {V Rust} t lo hi.
Arguments Member {V Rust} t literals.
Arguments Or {V Rust} branches.

Inductive eq_value (V : Type) : Type :=
| EVar (x : string)
| ELit (v : V).
Arguments EVar {V} x.
Arguments ELit {V} v.

Record equality (V : Type) : Type := Equality { eq_left : string; eq_right : eq_value V }.
Arguments Equality {V} eq_left eq_right.
Arguments eq_left {V} _.
Arguments eq_right {V} _.

Inductive capture (V Rust : Type) : Type :=
| CapLet (x : string) (e : Rust)
| CapGuard (e : Rust).
Arguments CapLet {V Rust} x e.
Arguments CapGuard {V Rust} e.

(** The translation function of an A-Domain capture (ir_cq.tex:205-207;
    passes.tex:75-82). *)
Inductive dfun : Type := DExact | DLower | DUpper.

Definition dfun_eqb (a b : dfun) : bool :=
  match a, b with DExact, DExact | DLower, DLower | DUpper, DUpper => true | _, _ => false end.

Lemma dfun_eqb_eq a b : dfun_eqb a b = true <-> a = b.
Proof. destruct a, b; simpl; split; congruence. Qed.

(** A declaration: relation name and declared column names, in order. *)
Definition decl : Type := (string * list string)%type.

(** Input instance: one finite list of positional tuples per relation. *)
Definition database (V : Type) : Type := list (string * list (list V)).

Section Relational.
Context {V Rust : Type} (H : Host V Rust).

Notation row := (row V).

(** Induction principle for the nested [Or] branches. *)
Section ConstraintInd.
Variable P : constraint V Rust -> Prop.
Hypothesis HCompare : forall l c r, P (Compare l c r).
Hypothesis HBetween : forall t lo hi, P (Between t lo hi).
Hypothesis HMember : forall t lits, P (Member t lits).
Hypothesis HOr : forall bs, Forall (Forall P) bs -> P (Or bs).

Fixpoint constraint_ind' (c : constraint V Rust) : P c :=
  match c with
  | Compare l o r => HCompare l o r
  | Between t lo hi => HBetween t lo hi
  | Member t lits => HMember t lits
  | Or bs =>
      HOr bs
        ((fix outer (bs : list (list (constraint V Rust))) : Forall (Forall P) bs :=
            match bs with
            | [] => Forall_nil _
            | b :: bs' =>
                Forall_cons b
                  ((fix inner (cs : list (constraint V Rust)) : Forall P cs :=
                      match cs with
                      | [] => Forall_nil _
                      | c :: cs' => Forall_cons c (constraint_ind' c) (inner cs')
                      end) b)
                  (outer bs')
            end) bs)
  end.
End ConstraintInd.

(** [v_h(t, rho)] (denotation.tex:40-41): a query value, a literal, or the
    once-host-evaluated value of a closed operand (read against host names
    only, never against the row). *)
Definition term_value (h rho : row) (t : term V Rust) : option V :=
  match t with
  | TVar x => lookup rho x
  | TLit v => Some v
  | TClosed e => rust_value H e (lookup h)
  end.

Definition cmp_holds (c : comparison) (a b : V) : bool :=
  match c with
  | CEq => v_eqb H a b
  | CNe => negb (v_eqb H a b)
  | CLt => v_leb H a b && negb (v_eqb H a b)
  | CLe => v_leb H a b
  | CGt => v_leb H b a && negb (v_eqb H a b)
  | CGe => v_leb H b a
  end.

(** denotation.tex:47-48,55: [=_R] is identity by the Leibniz premise; the
    order is the representation order. *)
Definition cmp_den (c : comparison) (a b : V) : Prop :=
  match c with
  | CEq => a = b
  | CNe => a <> b
  | CLt => v_leb H a b = true /\ a <> b
  | CLe => v_leb H a b = true
  | CGt => v_leb H b a = true /\ a <> b
  | CGe => v_leb H b a = true
  end.

Lemma cmp_holds_spec c a b : cmp_holds c a b = true <-> cmp_den c a b.
Proof.
  destruct c; simpl;
    rewrite ?andb_true_iff, ?negb_true_iff, ?(v_eqb_false H), ?(v_eqb_spec H); tauto.
Qed.

Fixpoint constraint_holds (h rho : row) (c : constraint V Rust) : option bool :=
  match c with
  | Compare l op r =>
      a <- term_value h rho l ;; b <- term_value h rho r ;; Some (cmp_holds op a b)
  | Between t lo hi =>
      a <- term_value h rho t ;; l <- term_value h rho lo ;; u <- term_value h rho hi ;;
      Some (v_leb H l a && v_leb H a u)
  | Member t lits =>
      a <- term_value h rho t ;; Some (existsb (v_eqb H a) lits)
  | Or bs => existsM (forallM (constraint_holds h rho)) bs
  end.

(** Membership is a disjunction of representation equalities, an inclusive
    range uses the order at both ends, [&&]/[||] are classical connectives
    (denotation.tex:49-57, ir_cq.tex:152-154). *)
Fixpoint constraint_den (h rho : row) (c : constraint V Rust) : Prop :=
  match c with
  | Compare l op r =>
      exists a b, term_value h rho l = Some a /\ term_value h rho r = Some b /\ cmp_den op a b
  | Between t lo hi =>
      exists a l u, term_value h rho t = Some a /\ term_value h rho lo = Some l /\
               term_value h rho hi = Some u /\ v_leb H l a = true /\ v_leb H a u = true
  | Member t lits =>
      exists a, term_value h rho t = Some a /\ exists v, In v lits /\ a = v
  | Or bs => any_P (all_P (constraint_den h rho)) bs
  end.

Lemma constraint_holds_sound h rho c b :
  constraint_holds h rho c = Some b -> (b = true <-> constraint_den h rho c).
Proof.
  revert b. induction c as [l op r|t lo hi|t lits|bs IH] using constraint_ind'; intros b E; simpl in *.
  - apply bind_some in E as [x [Ex E]]. apply bind_some in E as [y [Ey E]].
    inversion E; subst. rewrite cmp_holds_spec. split.
    + intros Hc. eauto.
    + intros [x' [y' [Ex' [Ey' Hc]]]]. congruence.
  - apply bind_some in E as [x [Ex E]]. apply bind_some in E as [l [El E]].
    apply bind_some in E as [u [Eu E]]. inversion E; subst.
    rewrite andb_true_iff. split.
    + intros [H1 H2]. exists x, l, u. auto.
    + intros [x' [l' [u' [Ex' [El' [Eu' [H1 H2]]]]]]].
      rewrite Ex in Ex'; rewrite El in El'; rewrite Eu in Eu'.
      inversion Ex'; inversion El'; inversion Eu'; subst. auto.
  - apply bind_some in E as [x [Ex E]]. inversion E; subst.
    rewrite existsb_exists. split.
    + intros [v [Hv Ev]]. apply (v_eqb_spec H) in Ev. subst. eauto.
    + intros [x' [Ex' [v [Hv Ev]]]]. rewrite Ex in Ex'. inversion Ex'; subst.
      exists v. split; auto. apply (v_eqb_spec H). reflexivity.
  - eapply existsM_spec; [|exact E].
    eapply Forall_impl; [|exact IH]. intros cs Hcs c Ec.
    eapply forallM_spec; [|exact Ec]. exact Hcs.
Qed.

Definition eq_value_of (rho : row) (e : eq_value V) : option V :=
  match e with EVar y => lookup rho y | ELit v => Some v end.

Definition equality_holds (rho : row) (e : equality V) : option bool :=
  a <- lookup rho (eq_left e) ;; b <- eq_value_of rho (eq_right e) ;; Some (v_eqb H a b).

(** A normalisation identity is a relational identity (ir_cq.tex:181-183). *)
Definition equality_den (rho : row) (e : equality V) : Prop :=
  exists a, lookup rho (eq_left e) = Some a /\ eq_value_of rho (eq_right e) = Some a.

Lemma equality_holds_sound rho e b :
  equality_holds rho e = Some b -> (b = true <-> equality_den rho e).
Proof.
  unfold equality_holds, equality_den. intros E.
  apply bind_some in E as [x [Ex E]]. apply bind_some in E as [y [Ey E]].
  inversion E; subst. rewrite (v_eqb_spec H). split.
  - intros <-. eauto.
  - intros [a [Ea Eb]]. congruence.
Qed.

(** Captures run once on the host, in dependency order, starting from the
    host names the enclosing Rust supplies ([params]).  A [let] capture binds
    a host name; an [if] capture gates the whole answer (ir_cq.tex:186-198).
    The result is the final host environment and the gate. *)
Fixpoint captures_eval (h : row) (cs : list (capture V Rust)) : option (row * bool) :=
  match cs with
  | [] => Some (h, true)
  | CapLet x e :: cs' =>
      v <- rust_value H e (lookup h) ;; captures_eval (update h x v) cs'
  | CapGuard e :: cs' =>
      b <- rust_test H e (lookup h) ;;
      r <- captures_eval h cs' ;;
      Some (fst r, b && snd r)
  end.

(** Output: head names are row values or capture names (WF-NF, ir_cq.tex:239-242;
    RA-H-Output, ir_ra.tex:126-130). *)
Definition output (h : row) (head : list string) (rho : row) : option (list V) :=
  mapM (fun x => match lookup rho x with Some v => Some v | None => lookup h x end) head.

Definition tuple_eqb : list V -> list V -> bool := list_eqb (v_eqb H).

Lemma tuple_eqb_sound a b : tuple_eqb a b = true -> a = b.
Proof. apply list_eqb_sound. intros x y. apply (v_eqb_spec H). Qed.

Definition row_eqb : row -> row -> bool :=
  list_eqb (fun p q => String.eqb (fst p) (fst q) && v_eqb H (snd p) (snd q)).

Lemma row_eqb_sound a b : row_eqb a b = true -> a = b.
Proof.
  apply list_eqb_sound. intros [x v] [y w] E. simpl in E.
  apply andb_true_iff in E as [E1 E2].
  apply String.eqb_eq in E1. apply (v_eqb_spec H) in E2. subst. reflexivity.
Qed.

Definition dedup_rows : list row -> list row := dedup row_eqb.

Lemma dedup_rows_In l r : In r (dedup_rows l) <-> In r l.
Proof. apply dedup_In. exact row_eqb_sound. Qed.

(** Declared input relations are present with tuples of the declared width. *)
Definition db_wf (decls : list decl) (db : database V) : bool :=
  forallb (fun d =>
    match assoc db (fst d) with
    | Some ts => forallb (fun t => Nat.eqb (List.length t) (List.length (snd d))) ts
    | None => false
    end) decls.

End Relational.
