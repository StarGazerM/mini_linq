(** * Validating the stages below RA′: IX and Physical

    [plan_equiv_reason p q] compares a reference RA′ plan [p] with a
    candidate RA′ plan [q]: equal declarations, captures and head, and then
    either syntactic identity ([plan_eqb], the exact erasure the Rust
    correspondence checks require, passes/cq-physical-lowering/src/correspondence.rs:12-27)
    or equivalent head-projected normal forms ([Symbolic.sym_plan] and
    [Validate.nf_equiv], as [Validate.validate_reason] compares W(q) with a
    plan).  [None]: accepted; [Some reason]: rejected.

    - [plan_equiv_sound]: an accepted candidate has the reference's answers,
      on every database and parameter row, for every host satisfying
      free-variable preservation.
    - [ix_validate] / [ix_validate_sound]: an IX program against the RA′
      plan it was produced from; its meaning is its RA′ program's
      (ir_ix.tex:32).
    - [physical_validate] / [physical_validate_sound]: a Physical program
      against an RA′ plan, through its erasure ([Physical.erase],
      ir_physical.tex:335-341); it also checks every probe/merge/semi key
      against the operands' derived headings, so that
      [physical_validate_keyed_sound] holds for the keyed reading of those
      reads ([PhysicalKeys.keyed_answers_den]). *)

From Stdlib Require Import List String Bool.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational NF Symbolic Validate RustFragment Concrete Group.
From MiniLinq Require RA Physical IX PhysicalKeys.

Local Open Scope string_scope.

Section Equiv.
Context {V Rust : Type} (H : Host V Rust) (reqb : Rust -> Rust -> bool).

Definition eqv_eqb (a b : eq_value V) : bool :=
  match a, b with
  | EVar x, EVar y => String.eqb x y
  | ELit u, ELit v => v_eqb H u v
  | _, _ => false
  end.

Definition equality_eqb (a b : equality V) : bool :=
  String.eqb (eq_left a) (eq_left b) && eqv_eqb (eq_right a) (eq_right b).

Definition names_eqb : list string -> list string -> bool := list_eqb String.eqb.

Definition origin_eqb (a b : RA.origin) : bool :=
  names_eqb (RA.o_free a) (RA.o_free b) && names_eqb (RA.o_interface a) (RA.o_interface b)
  && Bool.eqb (RA.o_fallback a) (RA.o_fallback b)
  && opt_eqb String.eqb (RA.o_over a) (RA.o_over b)
  && opt_eqb String.eqb (RA.o_domain a) (RA.o_domain b).

Definition op_eqb (a b : RA.operator V Rust) : bool :=
  match a, b with
  | RA.Unit, RA.Unit => true
  | RA.Rename R m C, RA.Rename R' m' C' =>
      String.eqb R R' && list_eqb (pair_eqb String.eqb String.eqb) m m'
      && list_eqb (pair_eqb String.eqb (term_eqb H reqb)) C C'
  | RA.NaturalJoin l r, RA.NaturalJoin l' r' => String.eqb l l' && String.eqb r r'
  | RA.Semijoin l r, RA.Semijoin l' r' => String.eqb l l' && String.eqb r r'
  | RA.Project r k, RA.Project r' k' => String.eqb r r' && names_eqb k k'
  | RA.Select r eqs cs, RA.Select r' eqs' cs' =>
      String.eqb r r' && list_eqb equality_eqb eqs eqs' && list_eqb (cons_eqb H reqb) cs cs'
  | RA.Guard r e s, RA.Guard r' e' s' => String.eqb r r' && reqb e e' && opt_eqb names_eqb s s'
  | RA.Bind r g x e s, RA.Bind r' g' x' e' s' =>
      String.eqb r r' && Bool.eqb g g' && String.eqb x x' && reqb e e' && opt_eqb names_eqb s s'
  | RA.Union rs o, RA.Union rs' o' => names_eqb rs rs' && opt_eqb origin_eqb o o'
  | RA.Anti cs l r, RA.Anti cs' l' r' => names_eqb cs cs' && String.eqb l l' && String.eqb r r'
  | RA.Group r k a, RA.Group r' k' a' => String.eqb r r' && names_eqb k k' && list_eqb aggregate_eqb a a'
  | _, _ => false
  end.

(** Syntactic identity of two plans. *)
Definition plan_eqb (p q : RA.plan V Rust) : bool :=
  list_eqb decl_eqb (RA.p_decls p) (RA.p_decls q)
  && list_eqb (capture_eqb reqb) (RA.p_captures p) (RA.p_captures q)
  && list_eqb (pair_eqb String.eqb op_eqb) (RA.p_defs p) (RA.p_defs q)
  && String.eqb (RA.p_output p) (RA.p_output q)
  && names_eqb (RA.p_head p) (RA.p_head q).

(** [None]: the candidate [q] is accepted against the reference [p]. *)
Definition plan_equiv_reason (p q : RA.plan V Rust) : option string :=
  if negb (list_eqb decl_eqb (RA.p_decls q) (RA.p_decls p)) then Some "declarations differ"
  else if negb (list_eqb (capture_eqb reqb) (RA.p_captures q) (RA.p_captures p)) then
    Some "captures differ"
  else if negb (names_eqb (RA.p_head q) (RA.p_head p)) then Some "output head differs"
  else if plan_eqb p q then None
  else
    match sym_plan H p with
    | None => Some "reference plan outside the normal-form fragment"
    | Some N1 =>
        match sym_plan H q with
        | None => Some "plan outside the normal-form fragment (unknown name or unbound constraint variable)"
        | Some N2 =>
            if nf_equiv H reqb nf_fuel nf_depth (map (proj_disj (RA.p_head p)) N1)
                 (map (proj_disj (RA.p_head p)) N2)
            then None
            else Some "not syntactically equal, and normal forms not proved equivalent"
        end
    end.

Hypothesis Hreqb : forall a b, reqb a b = true -> a = b.

Ltac eqb_facts :=
  repeat match goal with
         | E : _ && _ = true |- _ => apply andb_true_iff in E as [? ?]
         | E : String.eqb _ _ = true |- _ => apply str_eqb_sound in E
         | E : Bool.eqb _ _ = true |- _ => apply Bool.eqb_prop in E
         | E : v_eqb _ _ _ = true |- _ => apply (v_eqb_sound H) in E
         | E : reqb _ _ = true |- _ => apply Hreqb in E
         | E : names_eqb _ _ = true |- _ => apply (list_eqb_sound _ str_eqb_sound) in E
         end; subst.

Lemma eqv_eqb_sound a b : eqv_eqb a b = true -> a = b.
Proof. destruct a, b; simpl; intros E; try discriminate; eqb_facts; reflexivity. Qed.

Lemma equality_eqb_sound a b : equality_eqb a b = true -> a = b.
Proof.
  destruct a as [x u], b as [y v]. unfold equality_eqb. simpl. intros E. eqb_facts.
  apply eqv_eqb_sound in H1. subst. reflexivity.
Qed.

Lemma names_eqb_sound a b : names_eqb a b = true -> a = b.
Proof. apply (list_eqb_sound _ str_eqb_sound). Qed.

Lemma origin_eqb_sound a b : origin_eqb a b = true -> a = b.
Proof.
  destruct a, b. unfold origin_eqb. simpl. intros E. eqb_facts.
  repeat match goal with
         | E : opt_eqb String.eqb _ _ = true |- _ => apply (opt_eqb_sound _ str_eqb_sound) in E
         end; subst; reflexivity.
Qed.

Ltac lists :=
  repeat match goal with
         | E : list_eqb (pair_eqb String.eqb String.eqb) _ _ = true |- _ =>
             apply (list_eqb_sound _ (pair_eqb_sound _ _ str_eqb_sound str_eqb_sound)) in E
         | E : list_eqb (pair_eqb String.eqb (term_eqb H reqb)) _ _ = true |- _ =>
             apply (list_eqb_sound _ (pair_eqb_sound _ _ str_eqb_sound (term_eqb_sound H reqb Hreqb))) in E
         | E : list_eqb equality_eqb _ _ = true |- _ => apply (list_eqb_sound _ equality_eqb_sound) in E
         | E : list_eqb (cons_eqb H reqb) _ _ = true |- _ =>
             apply (list_eqb_sound _ (cons_eqb_sound H reqb Hreqb)) in E
         | E : opt_eqb names_eqb _ _ = true |- _ => apply (opt_eqb_sound _ names_eqb_sound) in E
         | E : list_eqb aggregate_eqb _ _ = true |- _ => apply (list_eqb_sound _ aggregate_eqb_sound) in E
         | E : opt_eqb origin_eqb _ _ = true |- _ => apply (opt_eqb_sound _ origin_eqb_sound) in E
         | E : list_eqb decl_eqb _ _ = true |- _ => apply (list_eqb_sound _ decl_eqb_sound) in E
         | E : list_eqb (capture_eqb reqb) _ _ = true |- _ =>
             apply (list_eqb_sound _ (capture_eqb_sound reqb Hreqb)) in E
         end; subst.

Lemma op_eqb_sound a b : op_eqb a b = true -> a = b.
Proof. destruct a, b; simpl; intros E; try discriminate; eqb_facts; lists; reflexivity. Qed.

Lemma plan_eqb_sound p q : plan_eqb p q = true -> p = q.
Proof.
  destruct p, q. unfold plan_eqb. simpl. intros E. eqb_facts. lists.
  repeat match goal with
         | E : list_eqb (pair_eqb String.eqb op_eqb) _ _ = true |- _ =>
             apply (list_eqb_sound _ (pair_eqb_sound _ _ str_eqb_sound op_eqb_sound)) in E
         end; subst. reflexivity.
Qed.

Hypothesis Hfvp : FreeVariablePreservation H.

Theorem plan_equiv_sound p q :
  plan_equiv_reason p q = None ->
  forall db params t, RA.answers_den H db q params t <-> RA.answers_den H db p params t.
Proof.
  unfold plan_equiv_reason. intros E db params t.
  destruct (list_eqb decl_eqb (RA.p_decls q) (RA.p_decls p));
    cbn -[nf_equiv sym_plan plan_eqb names_eqb list_eqb] in E; [|discriminate].
  destruct (list_eqb (capture_eqb reqb) (RA.p_captures q) (RA.p_captures p)) eqn:Ec;
    cbn -[nf_equiv sym_plan plan_eqb names_eqb list_eqb] in E; [|discriminate].
  destruct (names_eqb (RA.p_head q) (RA.p_head p)) eqn:Eh;
    cbn -[nf_equiv sym_plan plan_eqb names_eqb list_eqb] in E; [|discriminate].
  destruct (plan_eqb p q) eqn:Ep.
  { apply plan_eqb_sound in Ep. subst. reflexivity. }
  destruct (sym_plan H p) as [N1|] eqn:E1; [|discriminate].
  destruct (sym_plan H q) as [N2|] eqn:E2; [|discriminate].
  destruct (nf_equiv H reqb nf_fuel nf_depth (map (proj_disj (RA.p_head p)) N1)
              (map (proj_disj (RA.p_head p)) N2)) eqn:Eq; [|discriminate].
  apply (list_eqb_sound _ (capture_eqb_sound reqb Hreqb)) in Ec.
  apply names_eqb_sound in Eh.
  exact (answers_by_nf H reqb Hreqb Hfvp q p N1 N2 Ec Eh E1 E2 Eq db params t).
Qed.

End Equiv.

(** ** The concrete host *)

(** IX against the RA′ plan it was produced from. *)
Definition ix_validate (ra : RA.plan value payload) (x : IX.program value payload) : option string :=
  plan_equiv_reason concrete_host payload_eqb ra (IX.ix_plan x).

Theorem ix_validate_sound ra x :
  ix_validate ra x = None ->
  forall db params t, IX.answers_den concrete_host db x params t <-> RA.answers_den concrete_host db ra params t.
Proof.
  intros E. apply (plan_equiv_sound concrete_host payload_eqb payload_eqb_sound
                     concrete_free_variable_preservation). exact E.
Qed.

(** Physical against an RA′ plan, through the Physical program's erasure,
    and every probe/merge/semi key the common heading of its operands
    ([PhysicalKeys.keys_check], PH-H-Keys). *)
Definition physical_validate (ra : RA.plan value payload) (ph : Physical.program value payload)
  : option string :=
  match plan_equiv_reason concrete_host payload_eqb ra (Physical.erase ph) with
  | Some m => Some m
  | None => PhysicalKeys.keys_check [] (Physical.ph_defs ph)
  end.

Theorem physical_validate_sound ra ph :
  physical_validate ra ph = None ->
  forall db params t,
    Physical.answers_den concrete_host db ph params t <-> RA.answers_den concrete_host db ra params t.
Proof.
  unfold physical_validate.
  destruct (plan_equiv_reason concrete_host payload_eqb ra (Physical.erase ph)) eqn:E; [discriminate|].
  intros _. apply (plan_equiv_sound concrete_host payload_eqb payload_eqb_sound
                     concrete_free_variable_preservation). exact E.
Qed.

(** The keyed reading of probe, merge and semi ([PhysicalKeys.keyed_answers_den])
    has the same answers. *)
Theorem physical_validate_keyed_sound ra ph :
  physical_validate ra ph = None ->
  forall db params t,
    PhysicalKeys.keyed_answers_den concrete_host db ph params t <-> RA.answers_den concrete_host db ra params t.
Proof.
  intros E db params t. rewrite <- (physical_validate_sound ra ph E db params t).
  apply PhysicalKeys.keyed_erasure. unfold physical_validate in E.
  destruct (plan_equiv_reason concrete_host payload_eqb ra (Physical.erase ph)); [discriminate|exact E].
Qed.

(** Diagnostic (not used by the validators): is the candidate syntactically
    the reference? *)
Definition exact_plan (ra q : RA.plan value payload) : bool := plan_eqb concrete_host payload_eqb ra q.
