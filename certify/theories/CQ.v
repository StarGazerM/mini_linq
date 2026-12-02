(** * CQ normal form: syntax and written-order denotation

    Syntax mirrors the normal form of [cq::Program]
    ([languages/cq-lang-cq/src/lib.rs:141-245], [normal.rs:21-115]):

    | Rocq              | Rust [cq::BodyItem]                          |
    |-------------------|----------------------------------------------|
    | [Positive R args] | [Positive { atom }], args distinct variables or literals (WF-NF) |
    | [Negation R args] | [Negation] ([!R(..)]): bound variable, constant or [_] |
    | [Identity e]      | [Equality] (normalisation identity)          |
    | [Where c]         | [Constraint] (explicit [where])              |
    | [Filter e]        | [Filter] ([if e]; also [if capture c])       |
    | [Let x e]         | [Let] with a single-identifier pattern       |
    | [For x e]         | [For] with a single-identifier pattern       |
    | [Block k bs]      | [Block] ([|] union or [else] fallback)       |

    [query] = [cq::Query] without [group] (aggregation is rejected), with its
    [captures] ([Let]/[Guard]; an A-Domain capture is a [Let] whose payload
    is the host's code, [Domain.v]).  Positive atom literals are values;
    closed atom operands are already a fresh column plus a relational
    equality to a closed term after A-Closed (ir_cq.tex:131-135).  A literal
    at a code-domain column is read as the closed reference [AClosed] to its
    A-DomainLiteral code capture, as RL-Occurrence reads it
    (passes.tex:897-899: [kappa_j(a) = @(k)]).

    Denotation (ir_cq.tex:253-256; denotation.tex:36-79, 141-162; guards.tex:87-96):
    [T X = Set_fin X] with [eta] and Kleisli [bind]; here a set of rows is a
    predicate [row -> Prop] and a body step is a Kleisli arrow
    [row -> row -> Prop]; [kleisli] composes the body in written order from
    the unit row [<>]; the head is applied last.  [interp_*] are the
    executable counterparts; [answers_sound] links them. *)

From Stdlib Require Import List String Bool.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational.

Inductive atom_arg (V Rust : Type) : Type :=
| AVar (x : string)
| ALit (v : V)
| AClosed (e : Rust).
Arguments AVar {V Rust} x.
Arguments ALit {V Rust} v.
Arguments AClosed {V Rust} e.

Inductive neg_arg (V Rust : Type) : Type :=
| NTerm (t : term V Rust)
| NWild.
Arguments NTerm {V Rust} t.
Arguments NWild {V Rust}.

Inductive kind : Type := Union | Fallback.

Inductive item (V Rust : Type) : Type :=
| Positive (relation : string) (args : list (atom_arg V Rust))
| Negation (relation : string) (args : list (neg_arg V Rust))
| Identity (e : equality V)
| Where (c : constraint V Rust)
| Filter (e : Rust)
| Let (x : string) (e : Rust)
| For (x : string) (e : Rust)
| Block (k : kind) (branches : list (list (item V Rust))).
Arguments Positive {V Rust} relation args.
Arguments Negation {V Rust} relation args.
Arguments Identity {V Rust} e.
Arguments Where {V Rust} c.
Arguments Filter {V Rust} e.
Arguments Let {V Rust} x e.
Arguments For {V Rust} x e.
Arguments Block {V Rust} k branches.

Record query (V Rust : Type) : Type := Query {
  head : list string;
  body : list (item V Rust);
  captures : list (capture V Rust);
}.
Arguments Query {V Rust} head body captures.
Arguments head {V Rust} _.
Arguments body {V Rust} _.
Arguments captures {V Rust} _.

Record program (V Rust : Type) : Type := Program {
  decls : list decl;
  query_of : query V Rust;
}.
Arguments Program {V Rust} decls query_of.
Arguments decls {V Rust} _.
Arguments query_of {V Rust} _.

Section CQ.
Context {V Rust : Type} (H : Host V Rust) (db : database V).

Notation row := (row V).
Notation item := (item V Rust).

Section ItemInd.
Variable P : item -> Prop.
Hypothesis HPositive : forall R args, P (Positive R args).
Hypothesis HNegation : forall R args, P (Negation R args).
Hypothesis HIdentity : forall e, P (Identity e).
Hypothesis HWhere : forall c, P (Where c).
Hypothesis HFilter : forall e, P (Filter e).
Hypothesis HLet : forall x e, P (Let x e).
Hypothesis HFor : forall x e, P (For x e).
Hypothesis HBlock : forall k bs, Forall (Forall P) bs -> P (Block k bs).

Fixpoint item_ind' (i : item) : P i :=
  match i with
  | Positive R args => HPositive R args
  | Negation R args => HNegation R args
  | Identity e => HIdentity e
  | Where c => HWhere c
  | Filter e => HFilter e
  | Let x e => HLet x e
  | For x e => HFor x e
  | Block k bs =>
      HBlock k bs
        ((fix outer (bs : list (list item)) : Forall (Forall P) bs :=
            match bs with
            | [] => Forall_nil _
            | b :: bs' =>
                Forall_cons b
                  ((fix inner (b : list item) : Forall P b :=
                      match b with
                      | [] => Forall_nil _
                      | i :: b' => Forall_cons i (item_ind' i) (inner b')
                      end) b)
                  (outer bs')
            end) bs)
  end.
End ItemInd.

(** ** Positive atoms (denotation.tex:29-33, 39)

    An occurrence restricts the declared relation at its literal positions,
    renames the remaining columns to its variables, and is joined with the
    incoming row: [delta_m(pi_dom m sigma_C I(R)) join {rho}].  A closed
    restriction [AClosed e] is the host-once value of [e] (read against the
    host names [h] only, as [term_value]).  The relational reading compares
    by identity; the interpreter by [v_eqb]. *)
Fixpoint atom_match (h : row) (args : list (atom_arg V Rust)) (t : list V) (rho : row) : option row :=
  match args, t with
  | [], [] => Some rho
  | ALit c :: args', v :: t' => if v_eqb H c v then atom_match h args' t' rho else None
  | AClosed e :: args', v :: t' =>
      match rust_value H e (lookup h) with
      | Some c => if v_eqb H c v then atom_match h args' t' rho else None
      | None => None
      end
  | AVar x :: args', v :: t' =>
      match lookup rho x with
      | Some w => if v_eqb H w v then atom_match h args' t' rho else None
      | None => atom_match h args' t' (update rho x v)
      end
  | _, _ => None
  end.

Fixpoint atom_den (h : row) (args : list (atom_arg V Rust)) (t : list V) (rho r : row) : Prop :=
  match args, t with
  | [], [] => r = rho
  | ALit c :: args', v :: t' => c = v /\ atom_den h args' t' rho r
  | AClosed e :: args', v :: t' => rust_value H e (lookup h) = Some v /\ atom_den h args' t' rho r
  | AVar x :: args', v :: t' =>
      (lookup rho x = Some v /\ atom_den h args' t' rho r) \/
      (lookup rho x = None /\ atom_den h args' t' (update rho x v) r)
  | _, _ => False
  end.

Lemma atom_match_spec h args t rho r : atom_match h args t rho = Some r <-> atom_den h args t rho r.
Proof.
  revert t rho. induction args as [|[x|c|e] args IH]; intros [|v t] rho; simpl;
    try (split; [discriminate|tauto]).
  - split; [intros E; inversion E; auto|intros ->; auto].
  - destruct (lookup rho x) as [w|] eqn:Ex.
    + destruct (v_eqb H w v) eqn:Ew.
      * apply (v_eqb_spec H) in Ew. subst. rewrite IH. split; [tauto|].
        intros [[_ Hr]|[Hn _]]; [exact Hr|discriminate].
      * apply (v_eqb_false H) in Ew. split; [discriminate|].
        intros [[Hs _]|[Hn _]]; [congruence|discriminate].
    + rewrite IH. split; [tauto|]. intros [[Hs _]|[_ Hr]]; [discriminate|exact Hr].
  - destruct (v_eqb H c v) eqn:Ec.
    + apply (v_eqb_spec H) in Ec. subst. rewrite IH. tauto.
    + apply (v_eqb_false H) in Ec. split; [discriminate|]. intros [Hcv _]. contradiction.
  - destruct (rust_value H e (lookup h)) as [c|] eqn:Ee.
    + destruct (v_eqb H c v) eqn:Ec.
      * apply (v_eqb_spec H) in Ec. subst. rewrite IH. tauto.
      * apply (v_eqb_false H) in Ec. split; [discriminate|]. intros [Hcv _]. congruence.
    + split; [discriminate|]. intros [Hcv _]. discriminate.
Qed.

(** ** Negated atoms (guards.tex:87-96): [{rho}] when no tuple matches, where
    a match compares variables and constants by identity and ignores [_]. *)
Fixpoint neg_match (h : row) (args : list (neg_arg V Rust)) (rho : row) (t : list V) : option bool :=
  match args, t with
  | [], [] => Some true
  | NWild :: args', _ :: t' => neg_match h args' rho t'
  | NTerm tm :: args', v :: t' =>
      a <- term_value H h rho tm ;; b <- neg_match h args' rho t' ;; Some (v_eqb H a v && b)
  | _, _ => Some false
  end.

Fixpoint neg_den (h : row) (args : list (neg_arg V Rust)) (rho : row) (t : list V) : Prop :=
  match args, t with
  | [], [] => True
  | NWild :: args', _ :: t' => neg_den h args' rho t'
  | NTerm tm :: args', v :: t' => term_value H h rho tm = Some v /\ neg_den h args' rho t'
  | _, _ => False
  end.

Lemma neg_match_sound h args rho t b :
  neg_match h args rho t = Some b -> (b = true <-> neg_den h args rho t).
Proof.
  revert t b. induction args as [|[tm|] args IH]; intros [|v t] b E; simpl in *;
    try (inversion E; subst; split; [discriminate|tauto]).
  - inversion E; subst. tauto.
  - apply bind_some in E as [a [Ea E]]. apply bind_some in E as [c [Ec E]].
    inversion E; subst. rewrite andb_true_iff, (v_eqb_spec H), (IH t c Ec).
    split; [intros [-> Hc]; auto|intros [Ha Hc]; split; [congruence|exact Hc]].
  - apply IH. exact E.
Qed.

(** ** Block interfaces (denotation.tex:141-153; ir_cq.tex:105-107)

    [I] is the set of names bound in every branch; branch rows are projected
    to the incoming names plus [I] (the prefix columns not used inside the
    block are unchanged, so this is [rho] joined with [pi_{F u I}]). *)
Fixpoint common (ls : list (list string)) : list string :=
  match ls with
  | [] => []
  | [l] => l
  | l :: ls' => filter (fun x => mem x (common ls')) l
  end.

Fixpoint item_binders (i : item) : list string :=
  match i with
  | Positive _ args => flat_map (fun a => match a with AVar x => [x] | _ => [] end) args
  | Let x _ => [x]
  | For x _ => [x]
  | Block _ bs => common (map (flat_map item_binders) bs)
  | _ => []
  end.

Definition block_keep (rho : row) (bs : list (list item)) : list string :=
  dom rho ++ common (map (flat_map item_binders) bs).

(** ** Executable interpreter *)

Fixpoint interp_body_with (F : item -> row -> option (list row)) (b : list item) (rho : row)
  : option (list row) :=
  match b with
  | [] => Some [rho]
  | i :: b' => rs <- F i rho ;; flat_mapM (interp_body_with F b') rs
  end.

Fixpoint interp_item (h : row) (i : item) (rho : row) {struct i} : option (list row) :=
  match i with
  | Positive R args =>
      ts <- assoc db R ;;
      Some (dedup_rows H (flat_map (fun t => match atom_match h args t rho with
                                             | Some r => [r] | None => [] end) ts))
  | Negation R args =>
      ts <- assoc db R ;; b <- existsM (neg_match h args rho) ts ;;
      Some (if b then [] else [rho])
  | Identity e => b <- equality_holds H rho e ;; Some (if b then [rho] else [])
  | Where c => b <- constraint_holds H h rho c ;; Some (if b then [rho] else [])
  | Filter e => b <- rust_test H e (env h rho) ;; Some (if b then [rho] else [])
  | Let x e => v <- rust_value H e (env h rho) ;; Some [update rho x v]
  | For x e => vs <- rust_iter H e (env h rho) ;; Some (dedup_rows H (map (update rho x) vs))
  | Block Union bs =>
      rs <- flat_mapM (fun b => interp_body_with (interp_item h) b rho) bs ;;
      Some (dedup_rows H (map (fun r => restrict r (block_keep rho bs)) rs))
  | Block Fallback bs =>
      rs <- firstM (fun b => interp_body_with (interp_item h) b rho) bs ;;
      Some (dedup_rows H (map (fun r => restrict r (block_keep rho bs)) rs))
  end.

Definition interp_body (h : row) (b : list item) (rho : row) : option (list row) :=
  interp_body_with (interp_item h) b rho.

(** ** Relational denotation *)

(** Written-order Kleisli composition: [A >>= f] with [eta] at the end. *)
Fixpoint kleisli (F : item -> row -> row -> Prop) (b : list item) (rho r : row) : Prop :=
  match b with
  | [] => r = rho
  | i :: b' => exists r', F i rho r' /\ kleisli F b' r' r
  end.

Fixpoint item_den (h : row) (i : item) (rho r : row) {struct i} : Prop :=
  match i with
  | Positive R args =>
      exists ts, assoc db R = Some ts /\ exists t, In t ts /\ atom_den h args t rho r
  | Negation R args =>
      exists ts, assoc db R = Some ts /\ r = rho /\ ~ (exists t, In t ts /\ neg_den h args rho t)
  | Identity e => r = rho /\ equality_den rho e
  | Where c => r = rho /\ constraint_den H h rho c
  | Filter e => r = rho /\ rust_test H e (env h rho) = Some true
  | Let x e => exists v, rust_value H e (env h rho) = Some v /\ r = update rho x v
  | For x e =>
      exists vs v, rust_iter H e (env h rho) = Some vs /\ In v vs /\ r = update rho x v
  | Block Union bs =>
      exists r', any_P (fun b => kleisli (item_den h) b rho r') bs /\
            r = restrict r' (block_keep rho bs)
  | Block Fallback bs =>
      exists r', first_P (fun b r' => kleisli (item_den h) b rho r') bs r' /\
            r = restrict r' (block_keep rho bs)
  end.

Definition body_den (h : row) (b : list item) (rho r : row) : Prop :=
  kleisli (item_den h) b rho r.

(** The meaning of a query: run captures once on the host; if every [if]
    capture holds, compose the body from the unit row, then apply the head. *)
Definition answers_den (p : program V Rust) (params : row) (t : list V) : Prop :=
  exists h, captures_eval H params (captures (query_of p)) = Some (h, true) /\
    exists rho, body_den h (body (query_of p)) [] rho /\ output h (head (query_of p)) rho = Some t.

Definition answers (p : program V Rust) (params : row) : option (list (list V)) :=
  if db_wf (decls p) db then
    hc <- captures_eval H params (captures (query_of p)) ;;
    if snd hc then
      rs <- interp_body (fst hc) (body (query_of p)) [] ;;
      ts <- mapM (output (fst hc) (head (query_of p))) rs ;;
      Some (dedup (tuple_eqb H) ts)
    else Some []
  else None.

(** ** Interpreter = denotation *)

Lemma in_dedup_map {A} (g : A -> row) (rs : list A) r :
  In r (dedup_rows H (map g rs)) <-> exists r', In r' rs /\ r = g r'.
Proof.
  rewrite dedup_rows_In, in_map_iff. split; intros [x [Hx Ex]]; eauto.
Qed.

Lemma in_singleton_iff {A} (x y : A) : In y [x] <-> y = x.
Proof. simpl. split; [intros [->|[]]; auto|intros ->; auto]. Qed.

Lemma guard_iff (b : bool) (P : Prop) (rho r : row) :
  (b = true <-> P) -> (In r (if b then [rho] else []) <-> r = rho /\ P).
Proof.
  destruct b; simpl; intros Hb; split.
  - intros [<-|[]]. split; auto. apply Hb. reflexivity.
  - intros [-> _]. auto.
  - intros [].
  - intros [_ HP]. apply Hb in HP. discriminate.
Qed.

Definition item_sound_prop (h : row) (i : item) : Prop :=
  forall rho rs, interp_item h i rho = Some rs -> forall r, In r rs <-> item_den h i rho r.

Definition body_sound_prop (h : row) (b : list item) : Prop :=
  forall rho rs, interp_body_with (interp_item h) b rho = Some rs ->
    forall r, In r rs <-> kleisli (item_den h) b rho r.

Lemma body_sound h b : Forall (item_sound_prop h) b -> body_sound_prop h b.
Proof.
  induction b as [|i b IH]; intros Hb rho rs E r; simpl in *.
  - inversion E; subst. rewrite in_singleton_iff. tauto.
  - inversion Hb as [|? ? Hi Hb']; subst.
    apply bind_some in E as [rs1 [E1 E2]].
    assert (Hf : Forall (fun x => forall ys,
                    interp_body_with (interp_item h) b x = Some ys ->
                    forall y, In y ys <-> kleisli (item_den h) b x y) rs1).
    { apply Forall_forall. intros x _ ys Ey y. exact (IH Hb' x ys Ey y). }
    rewrite (flat_mapM_spec _ _ _ _ Hf E2 r).
    split.
    + intros [x [Hx Hk]]. exists x. split; auto. apply (Hi rho rs1 E1). exact Hx.
    + intros [x [Hx Hk]]. exists x. split; auto. apply (Hi rho rs1 E1). exact Hx.
Qed.

Lemma item_sound h i : item_sound_prop h i.
Proof.
  induction i as [R args|R args|e|c|e|x e|x e|k bs IH] using item_ind';
    unfold item_sound_prop; intros rho rs E r; cbn [interp_item item_den] in *.
  - apply bind_some in E as [ts [Ets E]]. inversion E; subst.
    rewrite dedup_rows_In, in_flat_map_singleton. split.
    + intros [t [Ht Em]]. exists ts. split; auto. exists t. split; auto.
      apply atom_match_spec. exact Em.
    + intros [ts' [Ets' [t [Ht Hd]]]]. rewrite Ets in Ets'. inversion Ets'; subst.
      exists t. split; auto. apply atom_match_spec. exact Hd.
  - apply bind_some in E as [ts [Ets E]]. apply bind_some in E as [b [Eb E]].
    inversion E; subst.
    assert (Hb : b = true <-> any_P (neg_den h args rho) ts).
    { eapply existsM_spec; [|exact Eb]. apply Forall_forall. intros t _ c Ec.
      apply neg_match_sound. exact Ec. }
    rewrite any_P_iff in Hb. destruct b.
    + simpl. split; [tauto|]. intros [ts' [Ets' [_ Hn]]]. rewrite Ets in Ets'.
      inversion Ets'; subst. apply Hn. apply Hb. reflexivity.
    + rewrite in_singleton_iff. split.
      * intros ->. exists ts. split; auto. split; auto. intros Hex. apply Hb in Hex. discriminate.
      * intros [_ [_ [-> _]]]. reflexivity.
  - apply bind_some in E as [b [Eb E]]. inversion E; subst.
    apply guard_iff. exact (equality_holds_sound H rho e b Eb).
  - apply bind_some in E as [b [Eb E]]. inversion E; subst.
    apply guard_iff. exact (constraint_holds_sound H h rho c b Eb).
  - apply bind_some in E as [b [Eb E]]. inversion E; subst.
    apply guard_iff. rewrite Eb. split; [intros ->; reflexivity|intros Eq; inversion Eq; auto].
  - apply bind_some in E as [v [Ev E]]. inversion E; subst.
    rewrite in_singleton_iff. split.
    + intros ->. eauto.
    + intros [v' [Ev' ->]]. congruence.
  - apply bind_some in E as [vs [Evs E]]. inversion E; subst.
    rewrite in_dedup_map. split.
    + intros [v [Hv ->]]. exists vs, v. auto.
    + intros [vs' [v [Evs' [Hv ->]]]]. rewrite Evs in Evs'. inversion Evs'; subst. eauto.
  - assert (Hbr : Forall (body_sound_prop h) bs).
    { eapply Forall_impl; [|exact IH]. intros b Hb. apply body_sound. exact Hb. }
    assert (Hf : Forall (fun b => forall ys,
                    interp_body_with (interp_item h) b rho = Some ys ->
                    forall y, In y ys <-> kleisli (item_den h) b rho y) bs).
    { apply Forall_forall. intros b Hin ys Ey y.
      exact (proj1 (Forall_forall _ _) Hbr b Hin rho ys Ey y). }
    destruct k.
    + apply bind_some in E as [rs1 [E1 E2]]. inversion E2; subst.
      pose proof (flat_mapM_spec _ _ _ _ Hf E1) as Hs.
      rewrite in_dedup_map. split.
      * intros [r' [Hr' ->]]. exists r'. split; auto. apply any_P_iff. apply Hs. exact Hr'.
      * intros [r' [Hr' ->]]. exists r'. split; auto. apply Hs. apply any_P_iff. exact Hr'.
    + apply bind_some in E as [rs1 [E1 E2]]. inversion E2; subst.
      pose proof (firstM_spec _ _ _ _ Hf E1) as Hs.
      rewrite in_dedup_map. split.
      * intros [r' [Hr' ->]]. exists r'. split; auto. apply Hs. exact Hr'.
      * intros [r' [Hr' ->]]. exists r'. split; auto. apply Hs. exact Hr'.
Qed.

Theorem interp_body_sound h b rho rs :
  interp_body h b rho = Some rs -> forall r, In r rs <-> body_den h b rho r.
Proof.
  apply body_sound. apply Forall_forall. intros i _. apply item_sound.
Qed.

(** The executable answer set is exactly the denoted answer set whenever the
    interpreter returns (it returns [None] only on a malformed input or a
    Rust evaluation outside the totality premise). *)
Theorem answers_sound p params ts :
  answers p params = Some ts -> forall t, In t ts <-> answers_den p params t.
Proof.
  unfold answers, answers_den. intros E t.
  destruct (db_wf (decls p) db); [|discriminate].
  apply bind_some in E as [[h gate] [Ec E]]. simpl in E.
  destruct gate.
  - apply bind_some in E as [rs [Ers E]]. apply bind_some in E as [ts' [Ets E]].
    inversion E; subst.
    rewrite (dedup_In _ (tuple_eqb_sound H)), (mapM_spec _ _ _ Ets). split.
    + intros [rho [Hrho Eo]]. exists h. split; auto. exists rho. split; auto.
      apply (interp_body_sound h _ _ _ Ers). exact Hrho.
    + intros [h' [Ec' [rho [Hrho Eo]]]]. rewrite Ec in Ec'. inversion Ec'; subst.
      exists rho. split; auto. apply (interp_body_sound h' _ _ _ Ers). exact Hrho.
  - inversion E; subst. simpl. split; [tauto|].
    intros [h' [Ec' _]]. rewrite Ec in Ec'. discriminate.
Qed.

End CQ.
