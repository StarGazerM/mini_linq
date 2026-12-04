(** * The written-order translation W : CQ_NF → RA′ and its correctness

    [written p] states the CQ_NF body as an RA′ plan in written order, one
    definition per step, as the repository's written reference does
    (doc/formal/denotation.tex:60-65: "Written/Coarse VO … lowered by
    cq_relational_lowering::compile … no splitting, reordering, hoisted
    blocks or alias solving"; passes/cq-relational-lowering/src/structural.rs
    and block_contract.rs).  Starting from [unit]:

    - a positive atom [R(args)] is [rename R {col -> x} {col = lit}] joined
      with the prefix;
    - a negated atom is [anti[keys] prefix, select (rename R {..}) {..}] in the
      planners' encoding (passes/cq-relational-lowering/src/negation.rs
      [layout]/[obligation]): the first occurrence of each variable names its
      column; every other column (wildcard, literal, closed operand, repeated
      variable) gets a fresh name [#k] constrained by the select;
    - an identity / [where] is a [select]; [if] a [guard]; [let] / [for] a
      [bind];
    - a block evaluates every branch correlated with the prefix ("over" the
      prefix, block_contract.rs:118-133), projects it to the prefix names and
      the block interface, and unions the branches.  A fallback branch reads
      the prefix rows for which no earlier branch has a row
      ([anti[prefix] P_j, B_j]), the per-prefix-row reading of ir_ra.tex:168
      that block_fallback.ra realises (certify/README.md, finding 2).

    [written] is partial: it refuses atoms over undeclared relations, wrong
    arities, repeated column names, repeated variables in one positive atom,
    a fresh negation column name equal to a variable of the atom, and a
    [let]/[for] rebinding a name already bound.  WF-NF excludes all of them.

    [written_sound]: whenever [written p = Some w], for every database whose
    tuples have the declared widths, every host satisfying free-variable
    preservation, every parameter row and tuple,
    [RA.answers_den w t <-> CQ.answers_den p t]. *)

From Stdlib Require Import List String Bool Ascii PeanoNat Lia.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational NF Symbolic.
From MiniLinq Require CQ RA.

(** ** Generic row facts *)

Section RowFacts.
Context {V : Type}.

Lemma update_req (rho rho' : row V) x v : req rho rho' -> req (update rho x v) (update rho' x v).
Proof. intros E y. rewrite !lookup_update, E. reflexivity. Qed.

Lemma restrict_req (r r' : row V) keep : req r r' -> req (restrict r keep) (restrict r' keep).
Proof. intros E y. rewrite !lookup_restrict, E. reflexivity. Qed.

Lemma merge_req (x x' y y' : row V) : req x x' -> req y y' -> req (merge x y) (merge x' y').
Proof. intros Ex Ey k. rewrite !lookup_merge, Ex, Ey. reflexivity. Qed.

Lemma dom_req (rho rho' : row V) x : req rho rho' -> (In x (dom rho) <-> In x (dom rho')).
Proof. intros E. rewrite !lookup_in_dom, E. reflexivity. Qed.

Lemma mem_dom_req (rho rho' : row V) l x : req rho rho' -> mem x (dom rho ++ l) = mem x (dom rho' ++ l).
Proof.
  intros E. destruct (mem x (dom rho ++ l)) eqn:M1, (mem x (dom rho' ++ l)) eqn:M2; auto.
  - apply mem_In in M1. apply in_app_iff in M1. exfalso.
    assert (In x (dom rho' ++ l)) by (apply in_app_iff; destruct M1 as [M|M]; [left; apply (dom_req _ _ _ E); auto|auto]).
    apply mem_In in H. congruence.
  - apply mem_In in M2. apply in_app_iff in M2. exfalso.
    assert (In x (dom rho ++ l)) by (apply in_app_iff; destruct M2 as [M|M]; [left; apply (dom_req _ _ _ E); auto|auto]).
    apply mem_In in H. congruence.
Qed.

Lemma restrict_ext (r : row V) k1 k2 : (forall x, mem x k1 = mem x k2) -> restrict r k1 = restrict r k2.
Proof. intros E. unfold restrict. apply filter_ext. intros [x v]. simpl. apply E. Qed.

(** [rho] has exactly the names of [S]. *)
Definition domeq (rho : row V) (S : list string) : Prop := forall x, In x S <-> lookup rho x <> None.

Lemma domeq_req rho rho' S : domeq rho S -> req rho rho' -> domeq rho' S.
Proof. intros D E x. rewrite <- E. apply D. Qed.

Lemma mem_dom_domeq (rho : row V) S l x : domeq rho S -> mem x (dom rho ++ l) = mem x (S ++ l).
Proof.
  intros D. destruct (mem x (dom rho ++ l)) eqn:M1, (mem x (S ++ l)) eqn:M2; auto; exfalso.
  - apply mem_In, in_app_iff in M1.
    assert (In x (S ++ l)) by (apply in_app_iff; destruct M1 as [M|M]; [left; apply D; apply lookup_in_dom; auto|auto]).
    apply mem_In in H. congruence.
  - apply mem_In, in_app_iff in M2.
    assert (In x (dom rho ++ l)) by (apply in_app_iff; destruct M2 as [M|M]; [left; apply lookup_in_dom; apply D; auto|auto]).
    apply mem_In in H. congruence.
Qed.

(** Two rows with the same names that agree on them are equivalent. *)
Lemma domeq_agree_req (rho rho' : row V) S :
  domeq rho S -> domeq rho' S -> (forall x, In x S -> lookup rho x = lookup rho' x) -> req rho rho'.
Proof.
  intros D D' A x. destruct (in_dec string_dec x S) as [Hx|Hx]; auto.
  destruct (lookup rho x) eqn:E1; [exfalso; apply Hx; apply D; congruence|].
  destruct (lookup rho' x) eqn:E2; [exfalso; apply Hx; apply D'; congruence|]. reflexivity.
Qed.

End RowFacts.

(** ** CQ semantics respects row equivalence *)

Section CQFacts.
Context {V Rust : Type} (H : Host V Rust) (db : database V) (h : row V).
Hypothesis Hfvp : FreeVariablePreservation H.

Notation row := (row V).
Notation item := (CQ.item V Rust).
Notation item_den := (CQ.item_den H db h).

Lemma env_req (rho rho' : row) e : req rho rho' ->
  rust_value H e (env h rho) = rust_value H e (env h rho') /\
  rust_test H e (env h rho) = rust_test H e (env h rho') /\
  rust_iter H e (env h rho) = rust_iter H e (env h rho').
Proof. intros E. apply Hfvp. intros n _. unfold env. rewrite E. reflexivity. Qed.

Lemma atom_den_req args t (rho rho' r : row) :
  CQ.atom_den H h args t rho r -> req rho rho' -> exists r', CQ.atom_den H h args t rho' r' /\ req r r'.
Proof.
  revert t rho rho' r. induction args as [|[x|c|e] args IH]; intros [|v t] rho rho' r; simpl;
    try contradiction.
  - intros -> E. exists rho'. auto.
  - intros [[Ex Hr]|[Ex Hr]] E.
    + destruct (IH t rho rho' r Hr E) as [r' [Hr' Er]]. exists r'. split; auto. left. rewrite <- E. auto.
    + destruct (IH t (update rho x v) (update rho' x v) r Hr (update_req _ _ _ _ E)) as [r' [Hr' Er]].
      exists r'. split; auto. right. rewrite <- E. auto.
  - intros [<- Hr] E. destruct (IH t rho rho' r Hr E) as [r' [Hr' Er]]. exists r'. auto.
  - intros [Ee Hr] E. destruct (IH t rho rho' r Hr E) as [r' [Hr' Er]]. exists r'. auto.
Qed.

Lemma neg_den_req args (rho rho' : row) t : req rho rho' ->
  (CQ.neg_den H h args rho t <-> CQ.neg_den H h args rho' t).
Proof.
  intros E. revert t. induction args as [|[tm|] args IH]; intros [|v t]; simpl; try tauto.
  - rewrite (IH t). destruct tm; simpl; rewrite ?E; tauto.
  - apply IH.
Qed.

Lemma equality_den_req (rho rho' : row) e : req rho rho' -> (equality_den rho e <-> equality_den rho' e).
Proof.
  intros E. unfold equality_den, eq_value_of. rewrite E. destruct (eq_right e); rewrite ?E; tauto.
Qed.

Lemma constraint_den_req (rho rho' : row) c : req rho rho' ->
  (constraint_den H h rho c <-> constraint_den H h rho' c).
Proof.
  intros E. rewrite !(constraint_den_cden H h). apply cden_ext. intros x. apply E.
Qed.

Lemma first_P_transfer {A B} (P Q : A -> B -> Prop) (R : B -> B -> Prop) l y :
  first_P P l y ->
  (forall a, In a l -> forall z, P a z -> exists z', Q a z' /\ R z z') ->
  (forall a, In a l -> forall z', Q a z' -> exists z, P a z) ->
  exists y', first_P Q l y' /\ R y y'.
Proof.
  induction l as [|a l IH]; simpl; [tauto|]. intros [Hy|[Hn Hy]] HPQ HQP.
  - destruct (HPQ a (or_introl eq_refl) y Hy) as [y' [Hy' Ry]]. exists y'. auto.
  - destruct (IH Hy (fun a Ha => HPQ a (or_intror Ha)) (fun a Ha => HQP a (or_intror Ha))) as [y' [Hy' Ry]].
    exists y'. split; auto. right. split; auto. intros z' Hz'.
    destruct (HQP a (or_introl eq_refl) z' Hz') as [z Hz]. exact (Hn z Hz).
Qed.

Definition item_req (i : item) : Prop :=
  forall rho rho' r, item_den i rho r -> req rho rho' -> exists r', item_den i rho' r' /\ req r r'.

Lemma kleisli_req b : Forall item_req b ->
  forall rho rho' r, CQ.kleisli item_den b rho r -> req rho rho' ->
  exists r', CQ.kleisli item_den b rho' r' /\ req r r'.
Proof.
  induction b as [|i b IH]; simpl; intros Hb rho rho' r Hk E.
  - subst. exists rho'. auto.
  - inversion Hb as [|? ? Hi Hb']; subst.
    destruct Hk as [r1 [Hi1 Hk]]. destruct (Hi rho rho' r1 Hi1 E) as [r1' [Hi1' E1]].
    destruct (IH Hb' r1 r1' r Hk E1) as [r' [Hk' Er]]. exists r'. split; auto. exists r1'. auto.
Qed.

Lemma item_den_req i : item_req i.
Proof.
  induction i as [R args|R args|e|c|e|x e|x e|k bs IH] using CQ.item_ind';
    unfold item_req; intros rho rho' r Hi E; cbn [CQ.item_den] in *.
  - destruct Hi as [ts [Ets [t [Ht Hd]]]].
    destruct (atom_den_req args t rho rho' r Hd E) as [r' [Hd' Er]].
    exists r'. split; auto. exists ts. split; auto. exists t. auto.
  - destruct Hi as [ts [Ets [-> Hn]]]. exists rho'. split; auto.
    exists ts. split; auto. split; auto. intros [t [Ht Hd]]. apply Hn. exists t. split; auto.
    apply (neg_den_req args rho rho' t E). auto.
  - destruct Hi as [-> He]. exists rho'. split; auto. split; auto. apply (equality_den_req _ _ _ E). auto.
  - destruct Hi as [-> Hc]. exists rho'. split; auto. split; auto. apply (constraint_den_req _ _ _ E). auto.
  - destruct Hi as [-> Ht]. exists rho'. split; auto. split; auto.
    rewrite <- (proj1 (proj2 (env_req _ _ e E))). auto.
  - destruct Hi as [v [Ev ->]]. exists (update rho' x v). split; [|apply update_req; auto].
    exists v. split; auto. rewrite <- (proj1 (env_req _ _ e E)). auto.
  - destruct Hi as [vs [v [Evs [Hv ->]]]]. exists (update rho' x v). split; [|apply update_req; auto].
    exists vs, v. split; auto. rewrite <- (proj2 (proj2 (env_req _ _ e E))). auto.
  - assert (Hb : forall b, In b bs -> forall rho rho' r, CQ.kleisli item_den b rho r -> req rho rho' ->
                   exists r', CQ.kleisli item_den b rho' r' /\ req r r').
    { intros b Hb. apply kleisli_req. exact (proj1 (Forall_forall _ _) IH b Hb). }
    assert (Keep : forall z : row, restrict z (CQ.block_keep rho bs) = restrict z (CQ.block_keep rho' bs)).
    { intros z. apply restrict_ext. intros x. unfold CQ.block_keep. apply mem_dom_req. auto. }
    destruct k.
    + destruct Hi as [r1 [Hany ->]]. apply any_P_iff in Hany as [b [Hb1 Hk]].
      destruct (Hb b Hb1 rho rho' r1 Hk E) as [r1' [Hk' E1]].
      exists (restrict r1' (CQ.block_keep rho' bs)). split.
      * exists r1'. split; auto. apply any_P_iff. eauto.
      * rewrite Keep. apply restrict_req. auto.
    + destruct Hi as [r1 [Hfirst ->]].
      destruct (first_P_transfer (fun b r1 => CQ.kleisli item_den b rho r1)
                  (fun b r1 => CQ.kleisli item_den b rho' r1) req bs r1 Hfirst) as [r1' [Hf' E1]].
      * intros b Hb1 z Hz. exact (Hb b Hb1 rho rho' z Hz E).
      * intros b Hb1 z' Hz'. destruct (Hb b Hb1 rho' rho z' Hz' (req_sym _ _ E)) as [z [Hz _]]. eauto.
      * exists (restrict r1' (CQ.block_keep rho' bs)). split; [exists r1'; auto|].
        rewrite Keep. apply restrict_req. auto.
Qed.

Lemma kleisli_den_req b rho rho' r :
  CQ.kleisli item_den b rho r -> req rho rho' -> exists r', CQ.kleisli item_den b rho' r' /\ req r r'.
Proof. apply kleisli_req. apply Forall_forall. intros i _. apply item_den_req. Qed.

End CQFacts.

(** ** The translation *)

Definition wname (k : nat) : string := String "w"%char (unary k).

Lemma unary_inj m n : unary m = unary n -> m = n.
Proof.
  revert n. induction m as [|m IH]; intros [|n]; simpl; intros E; auto; try discriminate.
  inversion E. f_equal. auto.
Qed.

Lemma wname_inj m n : wname m = wname n -> m = n.
Proof. unfold wname. intros E. inversion E. apply unary_inj. auto. Qed.

Fixpoint nodupb (l : list string) : bool :=
  match l with [] => true | x :: l' => negb (mem x l') && nodupb l' end.

Lemma nodupb_NoDup l : nodupb l = true -> NoDup l.
Proof.
  induction l as [|x l IH]; simpl; intros E; constructor.
  - apply andb_true_iff in E as [E _]. apply negb_true_iff in E. intros Hin.
    apply mem_In in Hin. congruence.
  - apply andb_true_iff in E as [_ E]. auto.
Qed.

Section Translate.
Context {V Rust : Type}.
Notation item := (CQ.item V Rust).
Notation operator := (RA.operator V Rust).

Record wstate : Type := WState { w_next : nat; w_defs : list (string * operator) }.

Definition emit (st : wstate) (op : operator) : wstate * string :=
  (WState (S (w_next st)) (w_defs st ++ [(wname (w_next st), op)]), wname (w_next st)).

Definition avars (args : list (CQ.atom_arg V Rust)) : list string :=
  flat_map (fun a => match a with CQ.AVar x => [x] | _ => [] end) args.

Fixpoint atom_parts (cols : list string) (args : list (CQ.atom_arg V Rust))
  : option (list (string * string) * list (string * term V Rust)) :=
  match cols, args with
  | [], [] => Some ([], [])
  | c :: cols', CQ.AVar x :: args' => p <- atom_parts cols' args' ;; Some ((c, x) :: fst p, snd p)
  | c :: cols', CQ.ALit v :: args' => p <- atom_parts cols' args' ;; Some (fst p, (c, TLit v) :: snd p)
  | c :: cols', CQ.AClosed e :: args' => p <- atom_parts cols' args' ;; Some (fst p, (c, TClosed e) :: snd p)
  | _, _ => None
  end.

(** Negated atoms, position by position: position [i] reads column [i] of
    [R] under [neg_target args i]. *)
Definition negname (i : nat) : string := String "#"%char (unary i).

Fixpoint first_var (x : string) (args : list (CQ.neg_arg V Rust)) : option nat :=
  match args with
  | [] => None
  | CQ.NTerm (TVar y) :: args' => if String.eqb x y then Some 0 else option_map S (first_var x args')
  | _ :: args' => option_map S (first_var x args')
  end.

Definition is_first (args : list (CQ.neg_arg V Rust)) (x : string) (i : nat) : bool :=
  match first_var x args with Some j => Nat.eqb j i | None => false end.

Definition neg_target (args : list (CQ.neg_arg V Rust)) (i : nat) : string :=
  match nth_error args i with
  | Some (CQ.NTerm (TVar x)) => if is_first args x i then x else negname i
  | _ => negname i
  end.

Definition neg_eq (args : list (CQ.neg_arg V Rust)) (i : nat) : list (equality V) :=
  match nth_error args i with
  | Some (CQ.NTerm (TVar x)) => if is_first args x i then [] else [Equality (negname i) (EVar x)]
  | Some (CQ.NTerm (TLit v)) => [Equality (negname i) (ELit v)]
  | _ => []
  end.

Definition neg_cons (args : list (CQ.neg_arg V Rust)) (i : nat) : list (constraint V Rust) :=
  match nth_error args i with
  | Some (CQ.NTerm (TClosed e)) => [Compare (TVar (negname i)) Relational.CEq (TClosed e)]
  | _ => []
  end.

Definition neg_key (args : list (CQ.neg_arg V Rust)) (i : nat) : list string :=
  match nth_error args i with
  | Some (CQ.NTerm (TVar x)) => if is_first args x i then [x] else []
  | _ => []
  end.

Definition neg_positions (args : list (CQ.neg_arg V Rust)) : list nat := seq 0 (List.length args).
Definition neg_map (cols : list string) (args : list (CQ.neg_arg V Rust)) : list (string * string) :=
  map (fun i => (nth i cols ""%string, neg_target args i)) (neg_positions args).
Definition neg_eqs args : list (equality V) := flat_map (neg_eq args) (neg_positions args).
Definition neg_conss args : list (constraint V Rust) := flat_map (neg_cons args) (neg_positions args).
Definition neg_keys args : list string := flat_map (neg_key args) (neg_positions args).

Definition wres : Type := (wstate * string * list string)%type.

Definition next_input (k : CQ.kind) (S : list string) (Pj Bj : string) (st : wstate) : wstate * string :=
  match k with
  | CQ.Union => (st, Pj)
  | CQ.Fallback => emit st (RA.Anti S Pj Bj)
  end.

Fixpoint w_body_with (F : wstate -> string -> list string -> item -> option wres)
    (st : wstate) (P : string) (S : list string) (b : list item) : option wres :=
  match b with
  | [] => Some (st, P, S)
  | i :: b' =>
      match F st P S i with
      | Some (st1, P1, S1) => w_body_with F st1 P1 S1 b'
      | None => None
      end
  end.

Fixpoint w_branches_with (F : wstate -> string -> list string -> item -> option wres)
    (k : CQ.kind) (S keep : list string) (st : wstate) (Pj : string) (bs : list (list item))
  : option (wstate * list string) :=
  match bs with
  | [] => Some (st, [])
  | b :: bs' =>
      match w_body_with F st Pj S b with
      | Some (st1, Bj, _) =>
          let e2 := emit st1 (RA.Project Bj keep) in
          let e3 := next_input k S Pj Bj (fst e2) in
          match w_branches_with F k S keep (fst e3) (snd e3) bs' with
          | Some (st4, Qs) => Some (st4, snd e2 :: Qs)
          | None => None
          end
      | None => None
      end
  end.

Fixpoint w_item (decls : list decl) (st : wstate) (P : string) (S : list string) (i : item)
    {struct i} : option wres :=
  match i with
  | CQ.Positive R args =>
      match assoc decls R with
      | Some cols =>
          if nodupb cols && nodupb (avars args) then
            match atom_parts cols args with
            | Some (m, C) =>
                let e1 := emit st (RA.Rename R m C) in
                let e2 := emit (fst e1) (RA.NaturalJoin P (snd e1)) in
                Some (fst e2, snd e2, S ++ CQ.item_binders i)
            | None => None
            end
          else None
      | None => None
      end
  | CQ.Negation R args =>
      match assoc decls R with
      | Some cols =>
          if Nat.eqb (List.length cols) (List.length args) && nodupb cols &&
             nodupb (map snd (neg_map cols args)) then
            let e1 := emit st (RA.Rename R (neg_map cols args) []) in
            let e2 := emit (fst e1) (RA.Select (snd e1) (neg_eqs args) (neg_conss args)) in
            let e3 := emit (fst e2) (RA.Anti (neg_keys args) P (snd e2)) in
            Some (fst e3, snd e3, S ++ CQ.item_binders i)
          else None
      | None => None
      end
  | CQ.Identity e =>
      let e1 := emit st (RA.Select P [e] []) in Some (fst e1, snd e1, S ++ CQ.item_binders i)
  | CQ.Where c =>
      let e1 := emit st (RA.Select P [] [c]) in Some (fst e1, snd e1, S ++ CQ.item_binders i)
  | CQ.Filter e =>
      let e1 := emit st (RA.Guard P e None) in Some (fst e1, snd e1, S ++ CQ.item_binders i)
  | CQ.Let x e =>
      if mem x S then None
      else let e1 := emit st (RA.Bind P false x e None) in Some (fst e1, snd e1, S ++ CQ.item_binders i)
  | CQ.For x e =>
      if mem x S then None
      else let e1 := emit st (RA.Bind P true x e None) in Some (fst e1, snd e1, S ++ CQ.item_binders i)
  | CQ.Block k bs =>
      let keep := S ++ CQ.item_binders i in
      match w_branches_with (w_item decls) k S keep st P bs with
      | Some (st1, Qs) => let e2 := emit st1 (RA.Union Qs None) in Some (fst e2, snd e2, keep)
      | None => None
      end
  end.

Definition w_start : wstate := WState 1 [(wname 0, RA.Unit)].

(** W(q): the written-order RA′ plan of a CQ_NF program. *)
Definition written (p : CQ.program V Rust) : option (RA.plan V Rust) :=
  match w_body_with (w_item (CQ.decls p)) w_start (wname 0) [] (CQ.body (CQ.query_of p)) with
  | Some (st, out, _) =>
      Some (RA.Plan (CQ.decls p) (CQ.captures (CQ.query_of p)) (w_defs st) out (CQ.head (CQ.query_of p)))
  | None => None
  end.

End Translate.

(** ** Atom positions *)

Section Atoms.
Context {V Rust : Type} (H : Host V Rust) (h : row V).

Definition colval (cols : list string) (t : list V) (c : string) : option V := assoc (combine cols t) c.

Definition swap (m : list (string * string)) : list (string * string) := map (fun p => (snd p, fst p)) m.

Lemma index_of_nth cols (t : list V) c i :
  List.length t = List.length cols -> RA.index_of c cols = Some i -> nth_error t i = colval cols t c.
Proof.
  revert t i. induction cols as [|c0 cols IH]; intros [|t0 t] i Hl E; simpl in *; try discriminate.
  unfold colval. simpl. destruct (String.eqb c c0).
  - inversion E; subst. reflexivity.
  - destruct (RA.index_of c cols) as [j|] eqn:Ej; simpl in E; [|discriminate].
    inversion E; subst. simpl. apply IH; auto.
Qed.

Lemma index_of_in c cols : In c cols -> exists i, RA.index_of c cols = Some i.
Proof.
  induction cols as [|c0 cols IH]; simpl; [tauto|]. intros Hin.
  destruct (String.eqb c c0) eqn:E; [eauto|].
  apply String.eqb_neq in E. destruct Hin as [->|Hin]; [congruence|].
  destruct (IH Hin) as [i Ei]. rewrite Ei. simpl. eauto.
Qed.

Lemma colval_in cols (t : list V) c : List.length t = List.length cols -> In c cols -> exists v, colval cols t c = Some v.
Proof.
  revert t. induction cols as [|c0 cols IH]; intros [|t0 t] Hl Hin; simpl in *; try discriminate; [tauto|].
  unfold colval. simpl. destruct (String.eqb c c0) eqn:E; [eauto|].
  destruct Hin as [->|Hin]; [rewrite String.eqb_refl in E; discriminate|]. apply IH; auto.
Qed.

Lemma colval_tail c0 cols t0 (t : list V) c : c <> c0 -> colval (c0 :: cols) (t0 :: t) c = colval cols t c.
Proof. intros Hc. unfold colval. simpl. apply String.eqb_neq in Hc. rewrite Hc. reflexivity. Qed.

(** A rename of declared columns: the row reads [colval] through the mapping. *)
Lemma rename_sound cols (t : list V) m C prep y :
  List.length t = List.length cols ->
  RA.rename_prep H cols h m C = Some prep -> RA.constants_den (snd prep) t ->
  RA.rename_row (fst prep) t = Some y ->
  (forall p, In p C -> exists v, term_value H h [] (snd p) = Some v /\ colval cols t (fst p) = Some v) /\
  (forall x, lookup y x = obind (assoc (swap m) x) (colval cols t)).
Proof.
  intros Hl E Hc Er. unfold RA.rename_prep in E.
  apply bind_some in E as [idx [Eidx E]]. apply bind_some in E as [cs [Ecs E]].
  injection E as E. subst prep. simpl in Hc, Er. split.
  - clear Eidx Er. revert cs Ecs Hc. induction C as [|[c k] C IH]; simpl; intros cs Ecs Hc p Hp; [destruct Hp|].
    destruct (RA.index_of c cols) as [i|] eqn:Ei; simpl in Ecs; [|discriminate].
    destruct (term_value H h [] k) as [v|] eqn:Ev; simpl in Ecs; [|discriminate].
    apply bind_some in Ecs as [cs' [Ecs' Ecs]]. injection Ecs as Ecs. subst cs.
    destruct Hp as [<-|Hp].
    + exists v. split; auto. simpl. rewrite <- (index_of_nth _ _ _ _ Hl Ei). apply (Hc (i, v)). left. auto.
    + apply (IH cs'); auto. intros q Hq. apply Hc. right. auto.
  - clear Ecs Hc. revert idx y Eidx Er. induction m as [|[c x] m IH]; simpl; intros idx y Eidx Er z.
    + inversion Eidx; subst. inversion Er; subst. reflexivity.
    + destruct (RA.index_of c cols) as [i|] eqn:Ei; simpl in Eidx; [|discriminate].
      apply bind_some in Eidx as [idx' [Eidx' Eidx]]. injection Eidx as Eidx. subst idx.
      unfold RA.rename_row in Er. simpl in Er.
      destruct (nth_error t i) as [w|] eqn:Ew; simpl in Er; [|discriminate].
      apply bind_some in Er as [y' [Ey' Er]]. injection Er as Er. subst y.
      simpl. destruct (String.eqb z x); simpl.
      * rewrite <- (index_of_nth _ _ _ _ Hl Ei). auto.
      * apply (IH idx'); auto.
Qed.

Lemma rename_complete cols (t : list V) m C :
  List.length t = List.length cols -> (forall p, In p m -> In (fst p) cols) -> (forall p, In p C -> In (fst p) cols) ->
  (forall p, In p C -> exists v, term_value H h [] (snd p) = Some v /\ colval cols t (fst p) = Some v) ->
  exists prep y, RA.rename_prep H cols h m C = Some prep /\ RA.constants_den (snd prep) t /\
    RA.rename_row (fst prep) t = Some y.
Proof.
  intros Hl Hm HC Hc. unfold RA.rename_prep.
  assert (Gidx : exists idx, mapM (fun p => i <- RA.index_of (fst p) cols ;; Some (i, snd p)) m = Some idx /\
                    forall q, In q idx -> exists v, nth_error t (fst q) = Some v).
  { clear Hc HC. induction m as [|[c x] m IH]; simpl.
    - exists []. split; auto. intros q [].
    - destruct (index_of_in c cols (Hm (c, x) (or_introl eq_refl))) as [i Ei]. rewrite Ei. simpl.
      destruct (IH (fun p Hp => Hm p (or_intror Hp))) as [idx [E Hq]]. rewrite E. simpl.
      exists ((i, x) :: idx). split; auto. intros q [<-|Hin]; [|auto]. simpl.
      rewrite (index_of_nth _ _ _ _ Hl Ei). apply colval_in; [exact Hl|exact (Hm (c, x) (or_introl eq_refl))]. }
  destruct Gidx as [idx [Eidx Hidx]]. rewrite Eidx. simpl.
  assert (Gcs : exists cs, mapM (fun p => i <- RA.index_of (fst p) cols ;; v <- term_value H h [] (snd p) ;;
                                     Some (i, v)) C = Some cs /\ RA.constants_den cs t).
  { clear Hm Eidx Hidx. induction C as [|[c k] C IH]; simpl.
    - exists []. split; auto. intros q [].
    - destruct (index_of_in c cols (HC (c, k) (or_introl eq_refl))) as [i Ei]. rewrite Ei. simpl.
      destruct (Hc (c, k) (or_introl eq_refl)) as [v [Ev Ec]]. simpl in Ev, Ec. rewrite Ev. simpl.
      destruct (IH (fun p Hp => HC p (or_intror Hp)) (fun p Hp => Hc p (or_intror Hp))) as [cs [E Hcs]].
      rewrite E. simpl. exists ((i, v) :: cs). split; auto. intros q [<-|Hin]; [|auto].
      simpl. rewrite (index_of_nth _ _ _ _ Hl Ei). auto. }
  destruct Gcs as [cs [Ecs Hcs]]. rewrite Ecs. simpl.
  assert (Gy : exists y, RA.rename_row idx t = Some y).
  { clear Eidx. induction idx as [|q idx IH]; [exists []; reflexivity|].
    destruct (Hidx q (or_introl eq_refl)) as [w Ew]. destruct (IH (fun q' Hq' => Hidx q' (or_intror Hq'))) as [y Ey].
    exists ((snd q, w) :: y). unfold RA.rename_row in *. simpl. rewrite Ew. simpl. rewrite Ey. reflexivity. }
  destruct Gy as [y Ey]. exists (idx, cs), y. auto.
Qed.

(** Positive atoms: the CQ reading of [atom_den]. *)
Fixpoint avals (args : list (CQ.atom_arg V Rust)) (t : list V) (x : string) : option V :=
  match args, t with
  | CQ.AVar y :: args', v :: t' => if String.eqb x y then Some v else avals args' t' x
  | CQ.ALit _ :: args', _ :: t' | CQ.AClosed _ :: args', _ :: t' => avals args' t' x
  | _, _ => None
  end.

Fixpoint alits_ok (args : list (CQ.atom_arg V Rust)) (t : list V) : Prop :=
  match args, t with
  | [], [] => True
  | CQ.ALit c :: args', v :: t' => c = v /\ alits_ok args' t'
  | CQ.AClosed e :: args', v :: t' => rust_value H e (lookup h) = Some v /\ alits_ok args' t'
  | CQ.AVar _ :: args', _ :: t' => alits_ok args' t'
  | _, _ => False
  end.

Lemma avals_in args t x v : avals args t x = Some v -> In x (avars args).
Proof.
  revert t. induction args as [|[y|c|e] args IH]; intros [|w t]; simpl; try discriminate.
  - destruct (String.eqb x y) eqn:E; [apply String.eqb_eq in E; auto|]. intros Hv. right. eauto.
  - eauto.
  - eauto.
Qed.

Lemma atom_den_sound args t (rho r : row V) :
  NoDup (avars args) -> CQ.atom_den H h args t rho r ->
  alits_ok args t /\ (forall x v, avals args t x = Some v -> lookup rho x = None \/ lookup rho x = Some v) /\
  forall y, lookup r y = match lookup rho y with Some v => Some v | None => avals args t y end.
Proof.
  revert t rho. induction args as [|[x|c|e] args IH]; intros [|v t] rho Hnd Hd; simpl in *; try contradiction.
  - subst. split; auto. split; [discriminate|]. intros y. destruct (lookup rho y); auto.
  - inversion Hnd as [|? ? Hx Hnd']; subst.
    destruct Hd as [[Ex Hd]|[Ex Hd]].
    + destruct (IH t rho Hnd' Hd) as [Hlit [Hvar Hl]]. split; auto. split.
      * intros y w. destruct (String.eqb y x) eqn:E; [apply String.eqb_eq in E; subst; intros Ew; inversion Ew; subst; auto|].
        apply Hvar.
      * intros y. rewrite Hl. destruct (lookup rho y) eqn:Ey; auto.
        destruct (String.eqb y x) eqn:E; auto. apply String.eqb_eq in E. subst. congruence.
    + destruct (IH t (update rho x v) Hnd' Hd) as [Hlit [Hvar Hl]]. split; auto. split.
      * intros y w. destruct (String.eqb y x) eqn:E; [apply String.eqb_eq in E; subst; intros _; left; exact Ex|].
        intros Ew. pose proof (Hvar y w Ew) as Hy. rewrite lookup_update, E in Hy. exact Hy.
      * intros y. rewrite Hl, lookup_update. destruct (String.eqb y x) eqn:E.
        -- apply String.eqb_eq in E. subst. rewrite Ex. reflexivity.
        -- destruct (lookup rho y); auto.
  - destruct Hd as [<- Hd]. destruct (IH t rho Hnd Hd) as [Hlit [Hvar Hl]]. auto.
  - destruct Hd as [Ee Hd]. destruct (IH t rho Hnd Hd) as [Hlit [Hvar Hl]]. auto.
Qed.

Lemma atom_den_complete args t (rho : row V) :
  NoDup (avars args) -> alits_ok args t ->
  (forall x v, avals args t x = Some v -> lookup rho x = None \/ lookup rho x = Some v) ->
  exists r, CQ.atom_den H h args t rho r.
Proof.
  revert t rho. induction args as [|[x|c|e] args IH]; intros [|v t] rho Hnd Hlit Hvar; simpl in *;
    try contradiction; eauto.
  - inversion Hnd as [|? ? Hx Hnd']; subst.
    destruct (lookup rho x) as [w|] eqn:Ex.
    + destruct (Hvar x v) as [E|E]; [rewrite String.eqb_refl; auto|congruence|].
      rewrite Ex in E. inversion E; subst.
      destruct (IH t rho Hnd' Hlit) as [r Hr].
      * intros y w' Ey. apply Hvar. destruct (String.eqb y x) eqn:E'; auto.
        apply String.eqb_eq in E'. subst. exfalso. apply Hx. eapply avals_in; eauto.
      * exists r. left. auto.
    + destruct (IH t (update rho x v) Hnd' Hlit) as [r Hr].
      * intros y w' Ey. rewrite lookup_update. destruct (String.eqb y x) eqn:E'.
        -- apply String.eqb_eq in E'. subst. exfalso. apply Hx. eapply avals_in; eauto.
        -- apply Hvar. rewrite E'. auto.
      * exists r. right. auto.
  - destruct Hlit as [<- Hlit]. destruct (IH t rho Hnd Hlit Hvar) as [r Hr]. exists r. auto.
  - destruct Hlit as [Ee Hlit]. destruct (IH t rho Hnd Hlit Hvar) as [r Hr]. exists r. auto.
Qed.

Lemma atom_parts_len cols args p : atom_parts (V:=V) (Rust:=Rust) cols args = Some p -> List.length cols = List.length args.
Proof.
  revert args p. induction cols as [|c cols IH]; intros [|[x|v|e] args] p E; simpl in *; try discriminate; auto;
    apply bind_some in E as [q [Eq E]]; f_equal; eauto.
Qed.

Lemma atom_parts_spec cols args m C (t : list V) :
  NoDup cols -> atom_parts (Rust:=Rust) cols args = Some (m, C) -> List.length t = List.length cols ->
  (forall p, In p m -> In (fst p) cols) /\ (forall p, In p C -> In (fst p) cols) /\
  (forall x, obind (assoc (swap m) x) (colval cols t) = avals args t x) /\
  ((forall p, In p C -> exists v, term_value H h [] (snd p) = Some v /\ colval cols t (fst p) = Some v) <->
   alits_ok args t).
Proof.
  revert args m C t. induction cols as [|c cols IH]; intros [|[x|v|e] args] m C [|w t] Hnd E Hl;
    simpl in *; try discriminate.
  - inversion E; subst. simpl. split; [tauto|split; [tauto|split; [reflexivity|tauto]]].
  - apply bind_some in E as [[m' C'] [E' E]]. injection E as E1 E2. subst m C. simpl.
    inversion Hnd as [|? ? Hc Hnd']; subst.
    destruct (IH args m' C' t Hnd' E' (eq_add_S _ _ Hl)) as [Hm [HC [Hval Hlit]]]. split; [|split; [|split]].
    + intros p [<-|Hp]; auto.
    + intros p Hp; auto.
    + intros z. unfold swap. simpl. destruct (String.eqb z x); simpl.
      * unfold colval. simpl. rewrite String.eqb_refl. reflexivity.
      * rewrite <- Hval. unfold swap. destruct (assoc (map (fun p => (snd p, fst p)) m') z) as [c'|] eqn:A; simpl; auto.
        apply colval_tail. intros ->. apply Hc.
        apply assoc_in in A. apply in_map_iff in A as [[a b] [Eab Hab]]. inversion Eab; subst.
        exact (Hm _ Hab).
    + rewrite <- Hlit. split; intros Hcst p Hp; destruct (Hcst p Hp) as [u [Eu Ecu]]; exists u; split; auto;
        [rewrite colval_tail in Ecu|rewrite colval_tail]; auto; intros Eq; apply Hc; rewrite <- Eq; apply HC; auto.
  - apply bind_some in E as [[m' C'] [E' E]]. injection E as E1 E2. subst m C. simpl.
    inversion Hnd as [|? ? Hc Hnd']; subst.
    destruct (IH args m' C' t Hnd' E' (eq_add_S _ _ Hl)) as [Hm [HC [Hval Hlit]]]. split; [|split; [|split]].
    + intros p Hp; auto.
    + intros p [<-|Hp]; auto.
    + intros z. rewrite <- Hval. destruct (assoc (swap m') z) as [c'|] eqn:A; simpl; auto.
      apply colval_tail. intros ->. apply Hc.
      apply assoc_in in A. apply in_map_iff in A as [[a b] [Eab Hab]]. inversion Eab; subst.
      exact (Hm _ Hab).
    + rewrite <- Hlit. split.
      * intros Hcst. destruct (Hcst (c, TLit v) (or_introl eq_refl)) as [u [Eu Ecu]]. simpl in Eu, Ecu.
        inversion Eu; subst. unfold colval in Ecu. simpl in Ecu. rewrite String.eqb_refl in Ecu.
        inversion Ecu; subst. split; auto.
        intros p Hp. destruct (Hcst p (or_intror Hp)) as [u' [Eu' Ecu']]. exists u'. split; auto.
        rewrite colval_tail in Ecu'; auto. intros Eq. apply Hc. rewrite <- Eq. apply HC; auto.
      * intros [<- Hcst] p [<-|Hp].
        -- exists v. simpl. split; auto. unfold colval. simpl. rewrite String.eqb_refl. auto.
        -- destruct (Hcst p Hp) as [u [Eu Ecu]]. exists u. split; auto.
           rewrite colval_tail; auto. intros Eq. apply Hc. rewrite <- Eq. apply HC; auto.
  - apply bind_some in E as [[m' C'] [E' E]]. injection E as E1 E2. subst m C. simpl.
    inversion Hnd as [|? ? Hc Hnd']; subst.
    destruct (IH args m' C' t Hnd' E' (eq_add_S _ _ Hl)) as [Hm [HC [Hval Hlit]]]. split; [|split; [|split]].
    + intros p Hp; auto.
    + intros p [<-|Hp]; auto.
    + intros z. rewrite <- Hval. destruct (assoc (swap m') z) as [c'|] eqn:A; simpl; auto.
      apply colval_tail. intros ->. apply Hc.
      apply assoc_in in A. apply in_map_iff in A as [[a b] [Eab Hab]]. inversion Eab; subst.
      exact (Hm _ Hab).
    + rewrite <- Hlit. split.
      * intros Hcst. destruct (Hcst (c, TClosed e) (or_introl eq_refl)) as [u [Eu Ecu]]. simpl in Eu, Ecu.
        unfold colval in Ecu. simpl in Ecu. rewrite String.eqb_refl in Ecu.
        inversion Ecu; subst. split; auto.
        intros p Hp. destruct (Hcst p (or_intror Hp)) as [u' [Eu' Ecu']]. exists u'. split; auto.
        rewrite colval_tail in Ecu'; auto. intros Eq. apply Hc. rewrite <- Eq. apply HC; auto.
      * intros [Ee Hcst] p [<-|Hp].
        -- exists w. simpl. split; auto. unfold colval. simpl. rewrite String.eqb_refl. auto.
        -- destruct (Hcst p Hp) as [u [Eu Ecu]]. exists u. split; auto.
           rewrite colval_tail; auto. intros Eq. apply Hc. rewrite <- Eq. apply HC; auto.
Qed.

(** Negated atoms. *)
Lemma assoc_swap_unique (m : list (string * string)) c z :
  NoDup (map snd m) -> In (c, z) m -> assoc (swap m) z = Some c.
Proof.
  unfold swap. induction m as [|[c0 z0] m IH]; simpl; [tauto|]. intros Hnd Hin.
  inversion Hnd as [|? ? Hz0 Hnd']; subst.
  destruct Hin as [E|Hin].
  - injection E as <- <-. rewrite String.eqb_refl. reflexivity.
  - destruct (String.eqb z z0) eqn:Ez.
    + apply String.eqb_eq in Ez. subst z0. exfalso. apply Hz0. apply in_map_iff. exists (c, z). auto.
    + exact (IH Hnd' Hin).
Qed.

Lemma colval_nth cols (t : list V) i :
  NoDup cols -> List.length t = List.length cols -> i < List.length cols ->
  colval cols t (nth i cols ""%string) = nth_error t i.
Proof.
  revert t i. induction cols as [|c0 cols IH]; intros t i Hnd Hl Hi; [simpl in Hi; lia|].
  destruct t as [|t0 t]; [simpl in Hl; discriminate|].
  inversion Hnd as [|? ? Hc0 Hnd']; subst.
  destruct i as [|i].
  - unfold colval. simpl. rewrite String.eqb_refl. reflexivity.
  - change (nth (S i) (c0 :: cols) ""%string) with (nth i cols ""%string).
    change (nth_error (t0 :: t) (S i)) with (nth_error t i).
    simpl in Hl, Hi. rewrite colval_tail.
    + apply IH; auto; lia.
    + intros E. apply Hc0. rewrite <- E. apply nth_In. lia.
Qed.

Lemma first_var_nth x args j : first_var (V:=V) (Rust:=Rust) x args = Some j -> nth_error args j = Some (CQ.NTerm (TVar x)).
Proof.
  revert j. induction args as [|a args IH]; intros j E; [discriminate|].
  assert (Tail : option_map S (first_var x args) = Some j -> nth_error (a :: args) j = Some (CQ.NTerm (TVar x))).
  { destruct (first_var x args) as [k|] eqn:Ek; simpl; intros Ej; [|discriminate].
    injection Ej as <-. simpl. apply (IH k). first [exact Ek|reflexivity]. }
  destruct a as [[y|v|e]|]; simpl in E; auto.
  destruct (String.eqb x y) eqn:Exy; auto. apply String.eqb_eq in Exy. subst. injection E as <-. reflexivity.
Qed.

Lemma first_var_le x args i : nth_error args i = Some (CQ.NTerm (V:=V) (Rust:=Rust) (TVar x)) ->
  exists j, first_var x args = Some j /\ j <= i.
Proof.
  revert i. induction args as [|a args IH]; intros [|i] E; simpl in E; try discriminate.
  - injection E as ->. simpl. rewrite String.eqb_refl. exists 0. split; auto.
  - destruct (IH i E) as [k [Ek Hk]].
    assert (Tail : option_map S (first_var x args) = Some (S k)) by (rewrite Ek; reflexivity).
    destruct a as [[y|v|e]|]; simpl; try (exists (S k); split; [exact Tail|lia]).
    destruct (String.eqb x y); [exists 0; split; [reflexivity|lia]|exists (S k); split; [exact Tail|lia]].
Qed.

Lemma is_first_spec args x i : is_first (V:=V) (Rust:=Rust) args x i = true <-> first_var x args = Some i.
Proof.
  unfold is_first. destruct (first_var x args) as [j|]; [rewrite Nat.eqb_eq; split; congruence|split; discriminate].
Qed.

Lemma neg_target_var args i x : nth_error args i = Some (CQ.NTerm (V:=V) (Rust:=Rust) (TVar x)) ->
  neg_target args i = if is_first args x i then x else negname i.
Proof. intros E. unfold neg_target. rewrite E. reflexivity. Qed.

Lemma neg_target_other args i : (forall x, nth_error args i <> Some (CQ.NTerm (V:=V) (Rust:=Rust) (TVar x))) ->
  neg_target args i = negname i.
Proof. intros N. unfold neg_target. destruct (nth_error args i) as [[[x|c|e]|]|]; auto. exfalso. exact (N x eq_refl). Qed.

Lemma neg_den_nth args (rho : row V) t :
  CQ.neg_den H h args rho t <-> List.length args = List.length t /\
    forall i tm, nth_error args i = Some (CQ.NTerm tm) -> exists v, nth_error t i = Some v /\ term_value H h rho tm = Some v.
Proof.
  revert t. induction args as [|a args IH]; intros [|v t].
  - simpl. split; [intros _; split; [reflexivity|intros [|i] tm E; discriminate]|tauto].
  - simpl. split; [tauto|intros [E _]; discriminate].
  - destruct a; simpl; split; [tauto|intros [E _]; discriminate|tauto|intros [E _]; discriminate].
  - destruct a as [tm|]; simpl; rewrite IH; split.
    + intros [Ev [Hl Hn]]. split; [congruence|]. intros [|i] tm' E; simpl in E |- *.
      * injection E as <-. exists v. auto.
      * exact (Hn i tm' E).
    + intros [Hl Hn]. split.
      * destruct (Hn 0 tm eq_refl) as [w [Ew Etm]]. simpl in Ew. congruence.
      * split; [congruence|]. intros i tm' E. exact (Hn (S i) tm' E).
    + intros [Hl Hn]. split; [congruence|]. intros [|i] tm' E; simpl in E |- *; [discriminate|exact (Hn i tm' E)].
    + intros [Hl Hn]. split; [congruence|]. intros i tm' E. exact (Hn (S i) tm' E).
Qed.

(** The rows of [select (rename R (neg_map cols args)) (neg_eqs args) (neg_conss args)]
    built from tuple [t] agree with [rho] on [neg_keys args] exactly when
    [t] matches the negated atom under [rho]. *)
Lemma neg_rows cols args (t : list V) (rho y : row V) :
  NoDup cols -> List.length cols = List.length args -> List.length t = List.length cols ->
  NoDup (map snd (neg_map cols args)) ->
  (forall z, lookup y z = obind (assoc (swap (neg_map cols args)) z) (colval cols t)) ->
  ((all_P (equality_den y) (neg_eqs args) /\ all_P (constraint_den H h y) (neg_conss args) /\
    RA.agree_den (neg_keys args) rho y) <-> CQ.neg_den H h args rho t).
Proof.
  intros Nc Lca Lt Nt Hy.
  assert (F1 : forall i, i < List.length args -> lookup y (neg_target args i) = nth_error t i).
  { intros i Hi. rewrite Hy.
    assert (Hin : In (nth i cols ""%string, neg_target args i) (neg_map cols args)).
    { unfold neg_map. apply in_map_iff. exists i. split; auto. unfold neg_positions. apply in_seq. lia. }
    rewrite (assoc_swap_unique _ _ _ Nt Hin). simpl. apply colval_nth; auto. lia. }
  assert (Tv : forall i, i < List.length args -> exists v, nth_error t i = Some v).
  { intros i Hi. destruct (nth_error t i) eqn:E; eauto. apply nth_error_None in E. lia. }
  assert (Pos : forall i, i < List.length args -> In i (neg_positions args)).
  { intros i Hi. unfold neg_positions. apply in_seq. lia. }
  assert (Ti : forall i, i < List.length args -> (forall x, nth_error args i = Some (CQ.NTerm (TVar x)) ->
                 is_first args x i = false) -> lookup y (negname i) = nth_error t i).
  { intros i Hi Hx. rewrite <- (F1 i Hi). f_equal. unfold neg_target.
    destruct (nth_error args i) as [[[x|c|e]|]|] eqn:Ei; auto. rewrite (Hx x eq_refl). reflexivity. }
  assert (Tj : forall x j, first_var x args = Some j -> lookup y x = nth_error t j).
  { intros x j Ej. assert (Hj : j < List.length args).
    { apply nth_error_Some. rewrite (first_var_nth x args j Ej). discriminate. }
    rewrite <- (F1 j Hj). rewrite (neg_target_var _ _ _ (first_var_nth x args j Ej)).
    rewrite (proj2 (is_first_spec args x j) Ej). reflexivity. }
  rewrite neg_den_nth, !all_P_iff. unfold neg_eqs, neg_conss, neg_keys, RA.agree_den.
  split.
  - intros [Heq [Hcs Hag]]. split; [lia|]. intros i tm Ei.
    assert (Hi : i < List.length args) by (apply nth_error_Some; congruence).
    destruct (Tv i Hi) as [v Ev]. exists v. split; [exact Ev|].
    assert (Ni : forall x, CQ.NTerm tm = CQ.NTerm (TVar x) -> is_first args x i = false ->
                   lookup y (negname i) = nth_error t i).
    { intros x E' F. apply Ti; auto. intros x' Ex'. rewrite Ei in Ex'. congruence. }
    destruct tm as [x|c|e]; simpl.
    + destruct (first_var_le x args i Ei) as [j [Ej Hji]].
      assert (Kx : In x (flat_map (neg_key args) (neg_positions args))).
      { apply in_flat_map. exists j. split; [apply Pos; lia|].
        unfold neg_key. rewrite (first_var_nth x args j Ej), (proj2 (is_first_spec args x j) Ej). left. reflexivity. }
      rewrite (Hag x Kx), (Tj x j Ej).
      destruct (Nat.eq_dec j i) as [->|Hne]; [exact Ev|].
      assert (Nf : is_first args x i = false).
      { destruct (is_first args x i) eqn:F; auto. apply is_first_spec in F. congruence. }
      assert (Eq : In (Equality (negname i) (EVar x)) (flat_map (neg_eq args) (neg_positions args))).
      { apply in_flat_map. exists i. split; [apply Pos; lia|]. unfold neg_eq. rewrite Ei, Nf. left. reflexivity. }
      destruct (Heq _ Eq) as [a [Ea Eb]]. simpl in Ea, Eb. rewrite (Ni x eq_refl Nf) in Ea.
      rewrite <- (Tj x j Ej). congruence.
    + assert (Eq : In (Equality (negname i) (ELit c)) (flat_map (neg_eq args) (neg_positions args))).
      { apply in_flat_map. exists i. split; [apply Pos; lia|]. unfold neg_eq. rewrite Ei. left. reflexivity. }
      destruct (Heq _ Eq) as [a [Ea Eb]]. simpl in Ea, Eb.
      rewrite (Ti i Hi) in Ea by (intros x' Ex'; rewrite Ei in Ex'; discriminate). congruence.
    + assert (Cs : In (Compare (TVar (negname i)) Relational.CEq (TClosed e)) (flat_map (neg_cons args) (neg_positions args))).
      { apply in_flat_map. exists i. split; [apply Pos; lia|]. unfold neg_cons. rewrite Ei. left. reflexivity. }
      destruct (Hcs _ Cs) as [a [b [Ea [Eb Ec]]]]. simpl in Ea, Eb, Ec.
      rewrite (Ti i Hi) in Ea by (intros x' Ex'; rewrite Ei in Ex'; discriminate). congruence.
  - intros [Lat Hn].
    assert (Lim : forall i, In i (neg_positions args) -> i < List.length args).
    { intros i Hi. unfold neg_positions in Hi. apply in_seq in Hi. lia. }
    split; [|split].
    + intros e He. apply in_flat_map in He as [i [Hi He]]. apply Lim in Hi.
      unfold neg_eq in He. destruct (nth_error args i) as [[[x|c|ex]|]|] eqn:Ei; cbv beta iota in He;
        try contradiction.
      * destruct (is_first args x i) eqn:F; [contradiction|]. destruct He as [<-|[]].
        destruct (first_var_le x args i Ei) as [j [Ej Hji]].
        destruct (Hn i _ Ei) as [vi [Evi Ri]]. destruct (Hn j _ (first_var_nth x args j Ej)) as [vj [Evj Rj]].
        simpl in Ri, Rj. unfold equality_den. simpl. exists vi. split.
        -- rewrite (Ti i Hi); auto. intros x' Ex'. rewrite Ei in Ex'. injection Ex' as <-. exact F.
        -- rewrite (Tj x j Ej). congruence.
      * destruct He as [<-|[]]. destruct (Hn i _ Ei) as [vi [Evi Ri]]. simpl in Ri.
        unfold equality_den. simpl. exists vi. split; [|congruence].
        rewrite (Ti i Hi); auto. intros x' Ex'. rewrite Ei in Ex'. discriminate.
    + intros k Hk. apply in_flat_map in Hk as [i [Hi Hk]]. apply Lim in Hi.
      unfold neg_cons in Hk. destruct (nth_error args i) as [[[x|c|ex]|]|] eqn:Ei; cbv beta iota in Hk;
        try contradiction.
      destruct Hk as [<-|[]]. destruct (Hn i _ Ei) as [vi [Evi Ri]]. simpl in Ri. simpl.
      exists vi, vi. split; [|split; [exact Ri|reflexivity]].
      rewrite (Ti i Hi); auto. intros x' Ex'. rewrite Ei in Ex'. discriminate.
    + intros x Hx. apply in_flat_map in Hx as [i [Hi Hx]]. apply Lim in Hi.
      unfold neg_key in Hx. destruct (nth_error args i) as [[[x0|c|ex]|]|] eqn:Ei; cbv beta iota in Hx;
        try contradiction.
      destruct (is_first args x0 i) eqn:F; [|contradiction]. destruct Hx as [<-|[]].
      destruct (Hn i _ Ei) as [vi [Evi Ri]]. simpl in Ri. rewrite Ri.
      rewrite (Tj x0 i (proj1 (is_first_spec args x0 i) F)). congruence.
Qed.

End Atoms.

(** ** Correctness of W *)

Section Proof.
Context {V Rust : Type} (H : Host V Rust) (db : database V) (h : row V) (decls : list decl).
Hypothesis Hfvp : FreeVariablePreservation H.
Hypothesis Hwf : db_wf decls db = true.

Notation row := (row V).
Notation item := (CQ.item V Rust).
Notation operator := (RA.operator V Rust).
Notation item_den := (CQ.item_den H db h).
Notation kleisli := (CQ.kleisli item_den).

Definition den (st : wstate (V:=V) (Rust:=Rust)) : list (string * (row -> Prop)) :=
  RA.den_defs H db decls h [] (w_defs st).

Definition old (st : wstate (V:=V) (Rust:=Rust)) (n : string) : Prop := exists k, k < w_next st /\ n = wname k.

Definition ext (st st' : wstate (V:=V) (Rust:=Rust)) : Prop :=
  w_next st <= w_next st' /\ exists extra, w_defs st' = w_defs st ++ extra /\
    forall n, In n (map fst extra) -> exists k, w_next st <= k /\ n = wname k.

Definition seq_req (A B : row -> Prop) : Prop :=
  (forall r, A r -> exists s, B s /\ req r s) /\ (forall s, B s -> exists r, A r /\ req r s).

Lemma den_defs_app E ds1 ds2 :
  RA.den_defs H db decls h E (ds1 ++ ds2) = RA.den_defs H db decls h (RA.den_defs H db decls h E ds1) ds2.
Proof. revert E. induction ds1 as [|[n op] ds1 IH]; simpl; auto. Qed.

Lemma assoc_den_defs_fresh E ds n :
  ~ In n (map fst ds) -> assoc (RA.den_defs H db decls h E ds) n = assoc E n.
Proof.
  revert E. induction ds as [|[m op] ds IH]; simpl; intros E Hn; auto.
  rewrite IH; [|tauto]. simpl. destruct (String.eqb n m) eqn:Enm; auto.
  apply String.eqb_eq in Enm. subst. tauto.
Qed.

Lemma ext_refl st : ext st st.
Proof. split; auto. exists []. rewrite app_nil_r. split; auto. intros n []. Qed.

Lemma ext_trans st1 st2 st3 : ext st1 st2 -> ext st2 st3 -> ext st1 st3.
Proof.
  intros [L1 [x1 [E1 F1]]] [L2 [x2 [E2 F2]]]. split; [lia|]. exists (x1 ++ x2). split.
  - rewrite E2, E1, app_assoc. auto.
  - intros n Hn. rewrite map_app in Hn. apply in_app_iff in Hn as [Hn|Hn].
    + apply F1. auto.
    + destruct (F2 n Hn) as [k [Hk ->]]. exists k. split; [lia|auto].
Qed.

Lemma old_ext st st' n : ext st st' -> old st n -> old st' n.
Proof. intros [L _] [k [Hk ->]]. exists k. split; [lia|auto]. Qed.

Lemma rel_ext st st' n : ext st st' -> old st n -> RA.rel (den st') n = RA.rel (den st) n.
Proof.
  intros [L [extra [E F]]] [k [Hk ->]]. unfold den. rewrite E, den_defs_app. unfold RA.rel.
  rewrite assoc_den_defs_fresh; auto. intros Hin. destruct (F _ Hin) as [k' [Hk' Ew]].
  apply wname_inj in Ew. lia.
Qed.

Lemma emit_spec st (op : operator) :
  ext st (fst (emit st op)) /\ old (fst (emit st op)) (snd (emit st op)) /\
  forall r, RA.rel (den (fst (emit st op))) (snd (emit st op)) r <-> RA.den_op H db decls h (den st) op r.
Proof.
  unfold emit. simpl. split; [|split].
  - split; [cbn; lia|]. exists [(wname (w_next st), op)]. split; auto.
    intros n [<-|[]]. exists (w_next st). split; [cbn; lia|reflexivity].
  - exists (w_next st). split; [cbn; lia|reflexivity].
  - intros r. unfold den. simpl. rewrite den_defs_app. simpl. unfold RA.rel at 1. simpl.
    rewrite String.eqb_refl. reflexivity.
Qed.

Arguments next_input : simpl never.
Arguments neg_map : simpl never.
Arguments neg_eqs : simpl never.
Arguments neg_conss : simpl never.
Arguments neg_keys : simpl never.
Arguments emit : simpl never.

(** The CQ domain facts of one step: names are those of the prefix and the
    step's binders, and prefix values are kept. *)
Definition dom_ok (i : item) (S : list string) : Prop :=
  forall rho r, domeq rho S -> item_den i rho r ->
  domeq r (S ++ CQ.item_binders i) /\ forall x, In x S -> lookup r x = lookup rho x.

Definition body_dom_ok (b : list item) (S : list string) : Prop :=
  forall rho r, domeq rho S -> kleisli b rho r ->
  domeq r (S ++ flat_map CQ.item_binders b) /\ forall x, In x S -> lookup r x = lookup rho x.

Definition item_ok (i : item) : Prop :=
  forall st P S st' B S', w_item decls st P S i = Some (st', B, S') -> old st P ->
  (forall rho, RA.rel (den st) P rho -> domeq rho S) ->
  ext st st' /\ old st' B /\ S' = S ++ CQ.item_binders i /\ dom_ok i S /\
  seq_req (RA.rel (den st') B) (fun r => exists rho, RA.rel (den st) P rho /\ item_den i rho r).

Definition body_ok (b : list item) : Prop :=
  forall st P S st' B S', w_body_with (w_item decls) st P S b = Some (st', B, S') -> old st P ->
  (forall rho, RA.rel (den st) P rho -> domeq rho S) ->
  ext st st' /\ old st' B /\ S' = S ++ flat_map CQ.item_binders b /\ body_dom_ok b S /\
  seq_req (RA.rel (den st') B) (fun r => exists rho, RA.rel (den st) P rho /\ kleisli b rho r).

Lemma body_ok_of b : Forall item_ok b -> body_ok b.
Proof.
  induction b as [|i b IH]; intros Hb; unfold body_ok; intros st P S st' B S' E HP HD; simpl in E.
  - inversion E; subst. split; [apply ext_refl|split; [auto|split; [rewrite app_nil_r; auto|split]]].
    + intros rho r Hd Hk. simpl in Hk. subst. rewrite app_nil_r. auto.
    + split.
      * intros r Hr. exists r. split; [exists r; split; [auto|reflexivity]|apply req_refl].
      * intros s [rho [Hr Hk]]. simpl in Hk. subst. exists rho. split; auto. apply req_refl.
  - inversion Hb as [|? ? Hi Hb']; subst.
    destruct (w_item decls st P S i) as [[[st1 P1] S1]|] eqn:Ei; [|discriminate].
    destruct (Hi st P S st1 P1 S1 Ei HP HD) as [X1 [O1 [ES1 [D1 [Q1 Q2]]]]].
    assert (HD1 : forall rho, RA.rel (den st1) P1 rho -> domeq rho S1).
    { intros rho Hr. destruct (Q1 rho Hr) as [s [[rho0 [H0 Hs]] E1]].
      subst S1. apply (domeq_req s); [|apply req_sym; auto]. apply (D1 rho0 s); auto. }
    destruct (IH Hb' st1 P1 S1 st' B S' E O1 HD1) as [X2 [O2 [ES2 [D2 [R1 R2]]]]].
    split; [eapply ext_trans; eauto|split; [auto|split; [|split]]].
    + subst. simpl. rewrite app_assoc. auto.
    + intros rho r Hd [r1 [Hi1 Hk]]. destruct (D1 rho r1 Hd Hi1) as [Hd1 A1].
      subst S1. destruct (D2 r1 r Hd1 Hk) as [Hd2 A2]. simpl. rewrite app_assoc. split; auto.
      intros x Hx. rewrite A2 by (apply in_app_iff; auto). auto.
    + split.
      * intros r Hr. destruct (R1 r Hr) as [s [[r1 [Hr1 Hk]] Es]].
        destruct (Q1 r1 Hr1) as [r1' [[rho [Hrho Hi1]] E1]].
        destruct (kleisli_den_req H db h Hfvp b r1 r1' s Hk E1) as [s' [Hk' Es']].
        exists s'. split; [exists rho; split; auto; exists r1'; auto|eapply req_trans; eauto].
      * intros s [rho [Hrho [r1 [Hi1 Hk]]]].
        destruct (Q2 r1 (ex_intro _ rho (conj Hrho Hi1))) as [r1' [Hr1' E1]].
        destruct (kleisli_den_req H db h Hfvp b r1 r1' s Hk (req_sym _ _ E1)) as [s' [Hk' Es']].
        destruct (R2 s' (ex_intro _ r1' (conj Hr1' Hk'))) as [r [Hr Er]].
        exists r. split; auto. eapply req_trans; [exact Er|apply req_sym; auto].
Qed.

Lemma common_in x ls l : In x (CQ.common ls) -> In l ls -> In x l.
Proof.
  induction ls as [|l0 ls IH]; simpl; [tauto|]. intros Hx [<-|Hl].
  - destruct ls; auto. apply filter_In in Hx. tauto.
  - destruct ls as [|l1 ls']; [destruct Hl|]. apply filter_In in Hx as [_ Hx].
    apply mem_In in Hx. auto.
Qed.

Lemma first_P_in {A B} (P : A -> B -> Prop) l y : first_P P l y -> exists a, In a l /\ P a y.
Proof.
  induction l as [|a l IH]; simpl; [tauto|]. intros [Hy|[_ Hy]]; [eauto|].
  destruct (IH Hy) as [a' [Ha' Hy']]. eauto.
Qed.

Definition sel (k : CQ.kind) (bs : list (list item)) (rho r1 : row) : Prop :=
  match k with
  | CQ.Union => any_P (fun b => kleisli b rho r1) bs
  | CQ.Fallback => first_P (fun b r1 => kleisli b rho r1) bs r1
  end.

Lemma branches_ok k S keep bs : Forall body_ok bs ->
  forall st Pj st' Qs (G : row -> Prop) st0 P0,
  w_branches_with (w_item decls) k S keep st Pj bs = Some (st', Qs) ->
  old st Pj -> ext st0 st ->
  (forall rho, RA.rel (den st) Pj rho <-> RA.rel (den st0) P0 rho /\ G rho) ->
  (forall rho, RA.rel (den st0) P0 rho -> domeq rho S) ->
  ext st st' /\ (forall Q, In Q Qs -> old st' Q) /\ Forall (fun b => body_dom_ok b S) bs /\
  seq_req (fun r => exists Q, In Q Qs /\ RA.rel (den st') Q r)
          (fun r => exists rho r1, RA.rel (den st0) P0 rho /\ G rho /\ sel k bs rho r1 /\
                     r = restrict r1 keep).
Proof.
  induction bs as [|b bs IH]; intros Hbs st Pj st' Qs G st0 P0 E OP X0 HG HD0; cbn -[emit next_input] in E.
  - inversion E; subst. split; [apply ext_refl|split; [intros Q []|split; [constructor|split]]].
    + intros r [Q [[] _]].
    + intros s [rho [r1 [_ [_ [Hs _]]]]]. destruct k; destruct Hs.
  - inversion Hbs as [|? ? Hb Hbs']; subst.
    destruct (w_body_with (w_item decls) st Pj S b) as [[[st1 Bj] Sb]|] eqn:Eb; [|discriminate].
    assert (HDj : forall rho, RA.rel (den st) Pj rho -> domeq rho S) by (intros rho Hr; apply HD0; apply HG; auto).
    destruct (Hb st Pj S st1 Bj Sb Eb OP HDj) as [X1 [O1 [_ [D1 [B1 B2]]]]].
    destruct (emit_spec st1 (RA.Project Bj keep)) as [X2 [O2 E2]].
    destruct (emit st1 (RA.Project Bj keep)) as [st2 Qj] eqn:Eq2. simpl in X2, O2, E2.
    set (G' := fun rho => G rho /\ (k = CQ.Fallback -> ~ exists z, kleisli b rho z)).
    assert (Hstep : exists st3 Pn, next_input k S Pj Bj st2 = (st3, Pn) /\ ext st2 st3 /\ old st3 Pn /\
                      forall rho, RA.rel (den st3) Pn rho <-> RA.rel (den st0) P0 rho /\ G' rho).
    { assert (OPj2 : old st2 Pj) by (eapply old_ext; [|exact OP]; eapply ext_trans; eauto).
      assert (RPj : RA.rel (den st2) Pj = RA.rel (den st) Pj)
        by (apply rel_ext; [eapply ext_trans; eauto|exact OP]).
      destruct k.
      - exists st2, Pj. split; [reflexivity|]. split; [apply ext_refl|split; auto].
        intros rho. rewrite RPj, HG. unfold G'. split; [intros [? ?]; split; auto; split; auto; discriminate|tauto].
      - destruct (emit_spec st2 (RA.Anti S Pj Bj)) as [X3 [O3 E3]].
        destruct (emit st2 (RA.Anti S Pj Bj)) as [st3 Pn] eqn:Eq3. simpl in X3, O3, E3.
        exists st3, Pn. split; [unfold next_input; exact Eq3|]. split; auto. split; auto. intros rho. rewrite E3. simpl.
        rewrite RPj. rewrite (rel_ext st1 st2 Bj X2 O1). unfold G'.
        split.
        + intros [Hr Hn]. apply HG in Hr as [Hr Gr]. split; auto. split; auto. intros _ [z Hz].
          apply Hn. destruct (B2 z (ex_intro _ rho (conj (proj2 (HG rho) (conj Hr Gr)) Hz))) as [y [Hy Ey]].
          exists y. split; auto. intros x Hx. rewrite Ey.
          destruct (D1 rho z (HDj rho (proj2 (HG rho) (conj Hr Gr))) Hz) as [_ A]. symmetry. auto.
        + intros [Hr [Gr Hn]]. split; [apply HG; auto|]. intros [y [Hy Hag]].
          apply (Hn eq_refl). destruct (B1 y Hy) as [z [[rho' [Hrho' Hz]] Ey]].
          assert (Drho : domeq rho S) by (apply HD0; auto).
          assert (Drho' : domeq rho' S) by (apply HDj; auto).
          destruct (D1 rho' z Drho' Hz) as [_ A].
          assert (Er0 : req rho' rho).
          { apply (domeq_agree_req rho' rho S Drho' Drho). intros x Hx. rewrite <- A by auto.
            rewrite <- Ey. symmetry. apply Hag. auto. }
          destruct (kleisli_den_req H db h Hfvp b rho' rho z Hz Er0) as [z' [Hz' _]]. eauto. }
    destruct Hstep as [st3 [Pn [Est [X3 [O3 HG']]]]]. cbn -[emit next_input] in E. rewrite Est in E. cbn -[emit next_input] in E.
    destruct (w_branches_with (w_item decls) k S keep st3 Pn bs) as [[st4 Qs']|] eqn:Ebr; [|discriminate].
    inversion E; subst st' Qs.
    assert (X03 : ext st0 st3) by (eapply ext_trans; [exact X0|]; eapply ext_trans; [exact X1|];
                                   eapply ext_trans; [exact X2|exact X3]).
    destruct (IH Hbs' st3 Pn st4 Qs' G' st0 P0 Ebr O3 X03 HG' HD0) as [X4 [O4 [D4 [R1 R2]]]].
    assert (X24 : ext st2 st4) by (eapply ext_trans; eauto).
    assert (RQj : RA.rel (den st4) Qj = RA.rel (den st2) Qj) by (apply rel_ext; auto).
    split; [eapply ext_trans; [exact X1|]; eapply ext_trans; [exact X2|exact X24]|].
    split; [intros Q [<-|HQ]; [eapply old_ext; eauto|auto]|].
    split; [constructor; auto|]. split.
    + intros r [Q [[<-|HQ] Hr]].
      * rewrite RQj in Hr. apply E2 in Hr. simpl in Hr. destruct Hr as [x [Hx ->]].
        destruct (B1 x Hx) as [z [[rho [Hrho Hz]] Ex]]. apply HG in Hrho as [Hrho Gr].
        exists (restrict z keep). split; [|apply restrict_req; auto].
        exists rho, z. split; auto. split; auto. split; auto. destruct k; simpl; auto.
      * destruct (R1 r (ex_intro _ Q (conj HQ Hr))) as [s [[rho [r1 [Hrho [Gr [Hs ->]]]]] Es]].
        exists (restrict r1 keep). split; auto. exists rho, r1. split; auto.
        destruct Gr as [Gr Gn]. split; auto. split; auto. destruct k; simpl; auto.
        right. split; auto. intros z Hz. apply (Gn eq_refl). eauto.
    + intros s [rho [r1 [Hrho [Gr [Hs ->]]]]].
      assert (Left : kleisli b rho r1 -> exists r, (exists Q, In Q (Qj :: Qs') /\ RA.rel (den st4) Q r) /\
                                         req r (restrict r1 keep)).
      { intros Hk. destruct (B2 r1 (ex_intro _ rho (conj (proj2 (HG rho) (conj Hrho Gr)) Hk))) as [x [Hx Ex]].
        exists (restrict x keep). split; [|apply restrict_req; auto].
        exists Qj. split; [left; auto|]. rewrite RQj. apply E2. simpl. exists x. auto. }
      destruct k; simpl in Hs.
      * destruct Hs as [Hk|Hs]; [apply Left; auto|].
        destruct (R2 (restrict r1 keep)) as [r [[Q [HQ Hr]] Er]].
        { exists rho, r1. split; auto. split; [split; auto; discriminate|]. split; auto. }
        exists r. split; auto. exists Q. split; auto. right. auto.
      * destruct Hs as [Hk|[Hn Hs]]; [apply Left; auto|].
        destruct (R2 (restrict r1 keep)) as [r [[Q [HQ Hr]] Er]].
        { exists rho, r1. split; auto. split; [split; auto; intros _ [z Hz]; exact (Hn z Hz)|]. split; auto. }
        exists r. split; auto. exists Q. split; auto. right. auto.
Qed.

Lemma wf_decl R cols : assoc decls R = Some cols ->
  exists ts, assoc db R = Some ts /\ forall t, In t ts -> List.length t = List.length cols.
Proof.
  intros Ed. unfold db_wf in Hwf. apply assoc_in in Ed.
  pose proof (proj1 (forallb_forall _ _) Hwf (R, cols) Ed) as Hd. simpl in Hd.
  destruct (assoc db R) as [ts|]; [|discriminate]. exists ts. split; auto.
  intros t Ht. apply (proj1 (forallb_forall _ _) Hd t) in Ht. apply Nat.eqb_eq. auto.
Qed.

Lemma atom_den_len args (t : list V) (rho r : row) : CQ.atom_den H h args t rho r -> List.length args = List.length t.
Proof.
  revert t rho. induction args as [|[x|c|e] args IH]; intros [|v t] rho Hd; simpl in *; try contradiction; auto.
  - destruct Hd as [[_ Hd]|[_ Hd]]; f_equal; eauto.
  - destruct Hd as [_ Hd]. f_equal. eauto.
  - destruct Hd as [_ Hd]. f_equal. eauto.
Qed.

Lemma avals_some args (t : list V) z :
  List.length args = List.length t -> In z (avars (Rust:=Rust) args) -> avals args t z <> None.
Proof.
  revert t. induction args as [|[x|c|e] args IH]; intros [|v t] Hl Hz; simpl in *; try discriminate; try contradiction.
  - destruct (String.eqb z x) eqn:E; [discriminate|]. destruct Hz as [->|Hz]; [rewrite String.eqb_refl in E; discriminate|].
    apply IH; auto.
  - apply IH; auto.
  - apply IH; auto.
Qed.

Lemma output_req h0 head (r s : row) : req r s -> output h0 head r = output h0 head s.
Proof.
  intros E. unfold output. induction head as [|x head IH]; simpl; auto. rewrite E, IH. reflexivity.
Qed.

Lemma item_ok_all i : item_ok i.
Proof.
  induction i as [R args|R args|e|c|e|x e|x e|k bs IH] using CQ.item_ind';
    unfold item_ok; intros st P S st' B S' E OP HD; cbn -[emit] in E.
  - (* positive atom *)
    destruct (assoc decls R) as [cols|] eqn:Ecols; [|discriminate].
    destruct (nodupb cols && nodupb (avars args)) eqn:End; [|discriminate].
    apply andb_true_iff in End as [Nc Na]. apply nodupb_NoDup in Nc. apply nodupb_NoDup in Na.
    destruct (atom_parts cols args) as [[m C]|] eqn:Ep; [|discriminate].
    destruct (emit_spec st (RA.Rename R m C)) as [X1 [O1 E1]].
    destruct (emit st (RA.Rename R m C)) as [st1 A] eqn:Eq1. simpl in X1, O1, E1. cbn -[emit] in E.
    destruct (emit_spec st1 (RA.NaturalJoin P A)) as [X2 [O2 E2]].
    destruct (emit st1 (RA.NaturalJoin P A)) as [st2 J] eqn:Eq2. simpl in X2, O2, E2. cbn -[emit] in E.
    inversion E; subst st' B S'. clear E.
    destruct (wf_decl R cols Ecols) as [ts [Ets Hlen]].
    assert (RP : RA.rel (den st1) P = RA.rel (den st) P) by (apply rel_ext; auto).
    split; [eapply ext_trans; eauto|split; [auto|split; [auto|split]]].
    + intros rho r Hd [ts' [Ets' [t [Ht Hat]]]]. rewrite Ets in Ets'. inversion Ets'; subst ts'.
      destruct (atom_den_sound H h args t rho r Na Hat) as [_ [_ Hl]]. split.
      * intros z. rewrite Hl, in_app_iff. split.
        -- intros [Hz|Hz].
           ++ apply Hd in Hz. destruct (lookup rho z); [discriminate|contradiction].
           ++ destruct (lookup rho z); [discriminate|]. apply avals_some; auto. eapply atom_den_len; eauto.
        -- destruct (lookup rho z) eqn:Ez; intros Hn.
           ++ left. apply Hd. congruence.
           ++ right. destruct (avals args t z) eqn:Ea; [|contradiction]. eapply avals_in; eauto.
      * intros z Hz. rewrite Hl. apply Hd in Hz. destruct (lookup rho z); [reflexivity|contradiction].
    + split.
      * intros r Hr. apply E2 in Hr. simpl in Hr. destruct Hr as [x [y [Hx [Hy [Hc ->]]]]].
        rewrite RP in Hx. apply E1 in Hy. simpl in Hy.
        destruct Hy as [cols' [ts' [prep [Ecols' [Ets' [Eprep [t [Ht [Hcd Er]]]]]]]]].
        rewrite Ecols in Ecols'. inversion Ecols'; subst cols'. rewrite Ets in Ets'. inversion Ets'; subst ts'.
        pose proof (Hlen t Ht) as Lt.
        destruct (rename_sound H h cols t m C prep y Lt Eprep Hcd Er) as [Hcst Hly].
        destruct (atom_parts_spec H h cols args m C t Nc Ep Lt) as [_ [_ [Hval Hlit]]].
        assert (Hvar : forall z v, avals args t z = Some v -> lookup x z = None \/ lookup x z = Some v).
        { intros z v Ev. destruct (lookup x z) eqn:Ex; auto. right. f_equal. apply (Hc z); auto.
          - apply lookup_in_dom. congruence.
          - rewrite Hly, Hval. auto. }
        destruct (atom_den_complete H h args t x Na (proj1 Hlit Hcst) Hvar) as [r' Hr'].
        exists r'. split; [exists x; split; auto; exists ts; split; auto; exists t; auto|].
        destruct (atom_den_sound H h args t x r' Na Hr') as [_ [_ Hl]].
        intros z. rewrite Hl, lookup_merge, Hly, Hval. reflexivity.
      * intros s [rho [Hrho [ts' [Ets' [t [Ht Hat]]]]]]. rewrite Ets in Ets'. inversion Ets'; subst ts'.
        pose proof (Hlen t Ht) as Lt.
        destruct (atom_parts_spec H h cols args m C t Nc Ep Lt) as [Hm [HC [Hval Hlit]]].
        destruct (atom_den_sound H h args t rho s Na Hat) as [Hl0 [Hvar Hl]].
        destruct (rename_complete H h cols t m C Lt Hm HC (proj2 Hlit Hl0)) as [prep [y [Eprep [Hcd Er]]]].
        destruct (rename_sound H h cols t m C prep y Lt Eprep Hcd Er) as [_ Hly].
        exists (merge rho y). split.
        -- apply E2. simpl. exists rho, y. split; [rewrite RP; auto|]. split.
           ++ apply E1. simpl. exists cols, ts, prep. repeat split; auto. exists t. auto.
           ++ split; auto. intros z v w _ Ev Ew. rewrite Hly, Hval in Ew.
              destruct (Hvar z w Ew) as [En|En]; congruence.
        -- intros z. rewrite Hl, lookup_merge, Hly, Hval. reflexivity.
  - (* negated atom *)
    destruct (assoc decls R) as [cols|] eqn:Ecols; [|discriminate].
    destruct (Nat.eqb (List.length cols) (List.length args) && nodupb cols &&
              nodupb (map snd (neg_map cols args))) eqn:End; [|discriminate].
    apply andb_true_iff in End as [End Nt]. apply andb_true_iff in End as [Lca Nc].
    apply Nat.eqb_eq in Lca. apply nodupb_NoDup in Nc. apply nodupb_NoDup in Nt.
    destruct (emit_spec st (RA.Rename R (neg_map cols args) [])) as [X1 [O1 E1]].
    destruct (emit st (RA.Rename R (neg_map cols args) [])) as [st1 N] eqn:Eq1.
    simpl in X1, O1, E1. cbn -[emit] in E.
    destruct (emit_spec st1 (RA.Select N (neg_eqs args) (neg_conss args))) as [X2 [O2 E2]].
    destruct (emit st1 (RA.Select N (neg_eqs args) (neg_conss args))) as [st2 F] eqn:Eq2.
    simpl in X2, O2, E2. cbn -[emit] in E.
    destruct (emit_spec st2 (RA.Anti (neg_keys args) P F)) as [X3 [O3 E3]].
    destruct (emit st2 (RA.Anti (neg_keys args) P F)) as [st3 A] eqn:Eq3.
    simpl in X3, O3, E3. cbn -[emit] in E.
    inversion E; subst st' B S'. clear E.
    destruct (wf_decl R cols Ecols) as [ts [Ets Hlen]].
    assert (X12 : ext st st2) by (eapply ext_trans; eauto).
    assert (RP : RA.rel (den st2) P = RA.rel (den st) P) by (apply rel_ext; auto).
    assert (Hm : forall p, In p (neg_map cols args) -> In (fst p) cols).
    { intros p Hp. unfold neg_map in Hp. apply in_map_iff in Hp as [i [<- Hi]].
      unfold neg_positions in Hi. apply in_seq in Hi. simpl. apply nth_In. lia. }
    assert (Key : forall rho, (exists y, RA.rel (den st2) F y /\ RA.agree_den (neg_keys args) rho y) <->
                         (exists t, In t ts /\ CQ.neg_den H h args rho t)).
    { intros rho. split.
      - intros [y [Hy Hag]]. apply E2 in Hy. simpl in Hy. destruct Hy as [Hy [Heq Hcs]].
        apply E1 in Hy. simpl in Hy.
        destruct Hy as [cols' [ts' [prep [Ecols' [Ets' [Eprep [t [Ht [Hcd Er]]]]]]]]].
        rewrite Ecols in Ecols'. inversion Ecols'; subst cols'. rewrite Ets in Ets'. inversion Ets'; subst ts'.
        pose proof (Hlen t Ht) as Lt.
        destruct (rename_sound H h cols t _ [] prep y Lt Eprep Hcd Er) as [_ Hly].
        exists t. split; auto. apply (neg_rows H h cols args t rho y Nc Lca Lt Nt Hly). auto.
      - intros [t [Ht Hn]]. pose proof (Hlen t Ht) as Lt.
        destruct (rename_complete H h cols t _ [] Lt Hm (fun p Hp => match Hp with end)
                    (fun p Hp => match Hp with end)) as [prep [y [Eprep [Hcd Er]]]].
        destruct (rename_sound H h cols t _ [] prep y Lt Eprep Hcd Er) as [_ Hly].
        apply (neg_rows H h cols args t rho y Nc Lca Lt Nt Hly) in Hn as [Heq [Hcs Hag]].
        exists y. split; auto. apply E2. simpl. split; auto.
        apply E1. simpl. exists cols, ts, prep. repeat split; auto. exists t. auto. }
    split; [eapply ext_trans; eauto|split; [auto|split; [auto|split]]].
    + intros rho r Hd [ts' [_ [-> _]]]. simpl. rewrite app_nil_r. auto.
    + split.
      * intros r Hr. apply E3 in Hr. simpl in Hr. destruct Hr as [Hr Hn]. rewrite RP in Hr.
        exists r. split; [|apply req_refl]. exists r. split; auto. exists ts. split; auto. split; auto.
        intros Hex. apply Hn. apply Key. auto.
      * intros s [rho [Hrho [ts' [Ets' [-> Hn]]]]]. rewrite Ets in Ets'. inversion Ets'; subst ts'.
        exists rho. split; [|apply req_refl]. apply E3. simpl. split; [rewrite RP; auto|].
        intros Hex. apply Hn. apply Key. auto.
  - (* identity *)
    destruct (emit_spec st (RA.Select P [e] [])) as [X1 [O1 E1]].
    destruct (emit st (RA.Select P [e] [])) as [st1 n] eqn:Eq1. simpl in X1, O1, E1. cbn -[emit] in E.
    inversion E; subst st' B S'. clear E.
    split; auto. split; auto. split; auto. split.
    + intros rho r Hd [-> _]. simpl. rewrite app_nil_r. auto.
    + split.
      * intros r Hr. apply E1 in Hr. simpl in Hr. destruct Hr as [Hr [[He _] _]].
        exists r. split; [|apply req_refl]. exists r. split; [exact Hr|split; [reflexivity|exact He]].
      * intros s [rho [Hrho [-> He]]]. exists rho. split; [|apply req_refl]. apply E1. simpl. repeat split; auto.
  - (* where *)
    destruct (emit_spec st (RA.Select P [] [c])) as [X1 [O1 E1]].
    destruct (emit st (RA.Select P [] [c])) as [st1 n] eqn:Eq1. simpl in X1, O1, E1. cbn -[emit] in E.
    inversion E; subst st' B S'. clear E.
    split; auto. split; auto. split; auto. split.
    + intros rho r Hd [-> _]. simpl. rewrite app_nil_r. auto.
    + split.
      * intros r Hr. apply E1 in Hr. simpl in Hr. destruct Hr as [Hr [_ [Hc _]]].
        exists r. split; [|apply req_refl]. exists r. split; [exact Hr|split; [reflexivity|exact Hc]].
      * intros s [rho [Hrho [-> Hc]]]. exists rho. split; [|apply req_refl]. apply E1. simpl. repeat split; auto.
  - (* if *)
    destruct (emit_spec st (RA.Guard P e None)) as [X1 [O1 E1]].
    destruct (emit st (RA.Guard P e None)) as [st1 n] eqn:Eq1. simpl in X1, O1, E1. cbn -[emit] in E.
    inversion E; subst st' B S'. clear E.
    split; auto. split; auto. split; auto. split.
    + intros rho r Hd [-> _]. simpl. rewrite app_nil_r. auto.
    + split.
      * intros r Hr. apply E1 in Hr. simpl in Hr. destruct Hr as [Hr Ht].
        exists r. split; [|apply req_refl]. exists r. split; [exact Hr|split; [reflexivity|exact Ht]].
      * intros s [rho [Hrho [-> Ht]]]. exists rho. split; [|apply req_refl]. apply E1. simpl. repeat split; auto.
  - (* let *)
    destruct (mem x S) eqn:Mx; [discriminate|].
    destruct (emit_spec st (RA.Bind P false x e None)) as [X1 [O1 E1]].
    destruct (emit st (RA.Bind P false x e None)) as [st1 n] eqn:Eq1. simpl in X1, O1, E1. cbn -[emit] in E.
    inversion E; subst st' B S'. clear E.
    split; auto. split; auto. split; auto. split.
    + intros rho r Hd [v [Ev ->]]. split.
      * intros z. rewrite in_app_iff, lookup_update. cbn [CQ.item_binders In]. destruct (String.eqb z x) eqn:Ez.
        -- apply String.eqb_eq in Ez. subst. split; [discriminate|auto].
        -- apply String.eqb_neq in Ez. pose proof (Hd z) as Hdz. split.
           ++ intros [Hz|[Hz|[]]]; [apply Hdz; auto|congruence].
           ++ intros Hn. left. apply Hdz. auto.
      * intros z Hz. rewrite lookup_update. destruct (String.eqb z x) eqn:Ez; auto.
        apply String.eqb_eq in Ez. subst. apply mem_In in Hz. congruence.
    + split.
      * intros r Hr. apply E1 in Hr. simpl in Hr. destruct Hr as [x0 [v [Hx0 [Ev ->]]]].
        exists (update x0 x v). split; [|apply req_refl]. exists x0. split; auto. exists v. auto.
      * intros s [rho [Hrho [v [Ev ->]]]]. exists (update rho x v). split; [|apply req_refl].
        apply E1. simpl. exists rho, v. auto.
  - (* for *)
    destruct (mem x S) eqn:Mx; [discriminate|].
    destruct (emit_spec st (RA.Bind P true x e None)) as [X1 [O1 E1]].
    destruct (emit st (RA.Bind P true x e None)) as [st1 n] eqn:Eq1. simpl in X1, O1, E1. cbn -[emit] in E.
    inversion E; subst st' B S'. clear E.
    split; auto. split; auto. split; auto. split.
    + intros rho r Hd [vs [v [Evs [Hv ->]]]]. split.
      * intros z. rewrite in_app_iff, lookup_update. cbn [CQ.item_binders In]. destruct (String.eqb z x) eqn:Ez.
        -- apply String.eqb_eq in Ez. subst. split; [discriminate|auto].
        -- apply String.eqb_neq in Ez. pose proof (Hd z) as Hdz. split.
           ++ intros [Hz|[Hz|[]]]; [apply Hdz; auto|congruence].
           ++ intros Hn. left. apply Hdz. auto.
      * intros z Hz. rewrite lookup_update. destruct (String.eqb z x) eqn:Ez; auto.
        apply String.eqb_eq in Ez. subst. apply mem_In in Hz. congruence.
    + split.
      * intros r Hr. apply E1 in Hr. simpl in Hr. destruct Hr as [x0 [vs [v [Hx0 [Evs [Hv ->]]]]]].
        exists (update x0 x v). split; [|apply req_refl]. exists x0. split; auto. exists vs, v. auto.
      * intros s [rho [Hrho [vs [v [Evs [Hv ->]]]]]]. exists (update rho x v). split; [|apply req_refl].
        apply E1. simpl. exists rho, vs, v. auto.
  - (* block *)
    assert (Hbs : Forall body_ok bs).
    { apply Forall_forall. intros b Hb. apply body_ok_of. exact (proj1 (Forall_forall _ _) IH b Hb). }
    set (keep := S ++ CQ.common (map (flat_map CQ.item_binders) bs)) in *.
    destruct (w_branches_with (w_item decls) k S keep st P bs) as [[st1 Qs]|] eqn:Ebr; [|discriminate].
    destruct (emit_spec st1 (RA.Union Qs None)) as [X2 [O2 E2]].
    destruct (emit st1 (RA.Union Qs None)) as [st2 U] eqn:Eq2. simpl in X2, O2, E2. cbn -[emit] in E.
    inversion E; subst st' B S'. clear E.
    destruct (branches_ok k S keep bs Hbs st P st1 Qs (fun _ => True) st P Ebr OP (ext_refl st)
                (fun rho => conj (fun Hr => conj Hr I) (fun Hr => proj1 Hr)) HD) as [X1 [O1 [Dbs [R1 R2]]]].
    assert (Keep : forall (rho r1 : row), domeq rho S -> restrict r1 (CQ.block_keep rho bs) = restrict r1 keep).
    { intros rho r1 Hd. apply restrict_ext. intros z. unfold CQ.block_keep, keep. simpl.
      apply mem_dom_domeq. auto. }
    assert (Sel : forall rho r, item_den (CQ.Block k bs) rho r <->
                           exists r1, sel k bs rho r1 /\ r = restrict r1 (CQ.block_keep rho bs)).
    { intros rho r. destruct k; reflexivity. }
    split; [eapply ext_trans; eauto|split; [auto|split; [reflexivity|split]]].
    + intros rho r Hd Hi. apply Sel in Hi as [r1 [Hs ->]].
      assert (Hb : exists b, In b bs /\ kleisli b rho r1).
      { destruct k; simpl in Hs; [apply any_P_iff in Hs; exact Hs|apply first_P_in in Hs; exact Hs]. }
      destruct Hb as [b [Hb Hk]].
      destruct (proj1 (Forall_forall _ _) Dbs b Hb rho r1 Hd Hk) as [Hd1 A1].
      rewrite (Keep rho r1 Hd). split.
      * intros z. change (In z keep <-> lookup (restrict r1 keep) z <> None).
        rewrite lookup_restrict. split.
        -- intros Hz. assert (Mz : mem z keep = true) by (apply mem_In; exact Hz). rewrite Mz.
           unfold keep in Hz. apply in_app_iff in Hz as [Hz|Hz].
           ++ rewrite A1 by auto. apply Hd. auto.
           ++ apply Hd1. apply in_app_iff. right.
              apply (common_in z (map (flat_map CQ.item_binders) bs)); [exact Hz|]. apply in_map. auto.
        -- destruct (mem z keep) eqn:Mz; [|intros Hn; exfalso; apply Hn; reflexivity].
           intros _. apply mem_In. auto.
      * intros z Hz. rewrite lookup_restrict.
        assert (Mz : mem z keep = true) by (apply mem_In; unfold keep; apply in_app_iff; auto).
        rewrite Mz. auto.
    + split.
      * intros r Hr. apply E2 in Hr. simpl in Hr. apply any_P_iff in Hr.
        destruct (R1 r Hr) as [s [[rho [r1 [Hrho [_ [Hs ->]]]]] Es]].
        exists (restrict r1 keep). split; auto. exists rho. split; auto. apply Sel. exists r1. split; auto.
        symmetry. apply Keep. auto.
      * intros s [rho [Hrho Hi]]. apply Sel in Hi as [r1 [Hs ->]].
        destruct (R2 (restrict r1 keep)) as [r [Hr Er]].
        { exists rho, r1. split; auto. }
        exists r. split; [apply E2; simpl; apply any_P_iff; auto|]. rewrite (Keep rho r1 (HD rho Hrho)). auto.
Qed.

Lemma written_body b st' out S' :
  w_body_with (w_item decls) w_start (wname 0) [] b = Some (st', out, S') ->
  seq_req (RA.rel (den st') out) (fun r => CQ.body_den H db h b [] r).
Proof.
  intros E.
  assert (Hb : body_ok b) by (apply body_ok_of; apply Forall_forall; intros i _; apply item_ok_all).
  assert (O0 : old w_start (wname 0)) by (exists 0; simpl; auto).
  assert (R0 : forall rho, RA.rel (den w_start) (wname 0) rho <-> rho = []).
  { intros rho. unfold den, w_start, RA.rel. simpl. rewrite ?String.eqb_refl. reflexivity. }
  assert (D0 : forall rho, RA.rel (den w_start) (wname 0) rho -> domeq rho []).
  { intros rho Hr. apply (proj1 (R0 rho)) in Hr. rewrite Hr. intros z. simpl. split; [tauto|]. intros Hn. exfalso. apply Hn. reflexivity. }
  destruct (Hb w_start (wname 0) [] st' out S' E O0 D0) as [_ [_ [_ [_ [R1 R2]]]]]. split.
  - intros r Hr. destruct (R1 r Hr) as [s [[rho [Hrho Hk]] Es]]. apply (proj1 (R0 rho)) in Hrho.
    subst rho. exists s. split; [exact Hk|exact Es].
  - intros s Hs. apply R2. exists []. split; [apply R0; reflexivity|exact Hs].
Qed.

End Proof.

(** W is correct: the RA′ answers of [written p] are the CQ answers of [p],
    for every database with declared widths and every host satisfying
    free-variable preservation. *)
Theorem written_sound {V Rust : Type} (H : Host V Rust) (Hfvp : FreeVariablePreservation H)
    (p : CQ.program V Rust) (w : RA.plan V Rust) :
  written p = Some w ->
  forall db, db_wf (CQ.decls p) db = true ->
  forall params t, RA.answers_den H db w params t <-> CQ.answers_den H db p params t.
Proof.
  unfold written. intros E db Hwf params t.
  destruct (w_body_with (w_item (CQ.decls p)) w_start (wname 0) [] (CQ.body (CQ.query_of p)))
    as [[[st out] S']|] eqn:Eb; [|discriminate].
  inversion E; subst w. clear E.
  unfold RA.answers_den, CQ.answers_den. simpl. split.
  - intros [h0 [Ec [rho [Hr Ho]]]]. exists h0. split; auto.
    destruct (proj1 (written_body H db h0 (CQ.decls p) Hfvp Hwf _ _ _ _ Eb) rho Hr) as [s [Hs Es]].
    exists s. split; auto. rewrite <- (output_req h0 _ _ _ Es). auto.
  - intros [h0 [Ec [rho [Hr Ho]]]]. exists h0. split; auto.
    destruct (proj2 (written_body H db h0 (CQ.decls p) Hfvp Hwf _ _ _ _ Eb) rho Hr) as [s [Hs Es]].
    exists s. split; auto. rewrite (output_req h0 _ _ _ Es). auto.
Qed.

(** The plan W(q) carries the program's declarations, captures and head. *)
Lemma written_fields {V Rust : Type} (p : CQ.program V Rust) w :
  written p = Some w ->
  RA.p_decls w = CQ.decls p /\ RA.p_captures w = CQ.captures (CQ.query_of p) /\
  RA.p_head w = CQ.head (CQ.query_of p).
Proof.
  unfold written. destruct (w_body_with _ _ _ _ _) as [[[st out] S']|]; intros E; inversion E; subst. auto.
Qed.
