(** * RA prime: syntax and denotation

    Syntax mirrors [cq_lang_ra::Program]/[Plan]/[Operator]
    ([languages/cq-lang-ra/src/lib.rs:72-193]) and the shared operator records
    of [cq_syntax::algebra] (algebra.rs:187-800):

    | Rocq                            | Rust [Operator]                                  |
    |---------------------------------|--------------------------------------------------|
    | [Unit]                          | [Unit]                                           |
    | [Rename R m C]                  | [Rename] [{source -> variable}] [constants {source = Const}] |
    | [NaturalJoin l r]               | [NaturalJoin]                                    |
    | [Semijoin l r]                  | [Semijoin]                                       |
    | [Project r keep]                | [Project ... keep {..}]                          |
    | [Select r eqs cs]               | [Select ... if (Theta)], [Theta = equalities + constraints] |
    | [Guard r e scope]               | [Guard ... if (e) [scope[..]]]                   |
    | [Bind r gen x e scope]          | [Bind ... with [for] x = (e) [scope[..]]], one-identifier pattern |
    | [Union rs origin]               | [Union r1, r2, ... [block free[F] interface[I] [fallback] [over p] [domain d]]] |
    | [Anti F l r]                    | [Anti [F] l, r]                                  |
    | [Group r keys aggs]             | [Group] [group r by [keys] { name : T = kind(arg); }] (algebra.rs:31-73); the types are dropped |

    [Group] means [Group.group_den] (RA-Group, rules.tsv; lib.rs:47-49,
    275-286): the groups of the input's distinct rows by the key values,
    one row per group with the keys and the folds; one row for an empty
    global input; [Group.group_interp] computes it ([group_interp_sound]).

    Meaning (ir_ra.tex:166-169 with the operator equations of
    denotation.tex:15-24 and RA-Union/RA-Anti, ir_ra.tex:61-67): each name
    denotes a finite set of rows, defined in DAG order.  [Environment]
    ([scope[..]]) and block origins are recorded metadata, not meaning: an
    expression evaluates against its row (its free variables are bound there by
    RA-H-Payloads) and a union is the union of its operands. *)

From Stdlib Require Import List String Bool.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational Group.

Record origin : Type := Origin {
  o_free : list string;
  o_interface : list string;
  o_fallback : bool;
  o_over : option string;
  o_domain : option string;
}.

Inductive operator (V Rust : Type) : Type :=
| Unit
| Rename (relation : string) (mapping : list (string * string))
         (constants : list (string * term V Rust))
| NaturalJoin (l r : string)
| Semijoin (l r : string)
| Project (input : string) (keep : list string)
| Select (input : string) (equalities : list (equality V)) (constraints : list (constraint V Rust))
| Guard (input : string) (e : Rust) (scope : option (list string))
| Bind (input : string) (generator : bool) (x : string) (e : Rust) (scope : option (list string))
| Union (operands : list string) (origin : option origin)
| Anti (columns : list string) (l r : string)
| Group (input : string) (keys : list string) (aggs : list aggregate).
Arguments Unit {V Rust}.
Arguments Rename {V Rust} relation mapping constants.
Arguments NaturalJoin {V Rust} l r.
Arguments Semijoin {V Rust} l r.
Arguments Project {V Rust} input keep.
Arguments Select {V Rust} input equalities constraints.
Arguments Guard {V Rust} input e scope.
Arguments Bind {V Rust} input generator x e scope.
Arguments Union {V Rust} operands origin.
Arguments Anti {V Rust} columns l r.
Arguments Group {V Rust} input keys aggs.

Record plan (V Rust : Type) : Type := Plan {
  p_decls : list decl;
  p_captures : list (capture V Rust);
  p_defs : list (string * operator V Rust);
  p_output : string;
  p_head : list string;
}.
Arguments Plan {V Rust} p_decls p_captures p_defs p_output p_head.
Arguments p_decls {V Rust} _.
Arguments p_captures {V Rust} _.
Arguments p_defs {V Rust} _.
Arguments p_output {V Rust} _.
Arguments p_head {V Rust} _.

Section RA.
Context {V Rust : Type} (H : Host V Rust) (db : database V).

Notation row := (row V).
Notation operator := (operator V Rust).

Fixpoint index_of (x : string) (cols : list string) : option nat :=
  match cols with
  | [] => None
  | c :: cols' => if String.eqb x c then Some 0 else option_map S (index_of x cols')
  end.

(** Column positions of a rename's mapping and the host-once values of its
    constants (ir_ra.tex:17-24): a constant is a literal or a closed capture
    reference, never a row value. *)
Definition rename_prep (cols : list string) (h : row) (mapping : list (string * string))
    (constants : list (string * term V Rust)) : option (list (nat * string) * list (nat * V)) :=
  idx <- mapM (fun p => i <- index_of (fst p) cols ;; Some (i, snd p)) mapping ;;
  cs <- mapM (fun p => i <- index_of (fst p) cols ;; v <- term_value H h [] (snd p) ;; Some (i, v))
             constants ;;
  Some (idx, cs).

Definition rename_row (idx : list (nat * string)) (t : list V) : option row :=
  mapM (fun p => v <- nth_error t (fst p) ;; Some (snd p, v)) idx.

Definition constants_hold (cs : list (nat * V)) (t : list V) : bool :=
  forallb (fun p => match nth_error t (fst p) with Some w => v_eqb H w (snd p) | None => false end) cs.

Definition constants_den (cs : list (nat * V)) (t : list V) : Prop :=
  forall p, In p cs -> nth_error t (fst p) = Some (snd p).

Lemma constants_hold_spec cs t : constants_hold cs t = true <-> constants_den cs t.
Proof.
  unfold constants_hold, constants_den. rewrite forallb_forall. split.
  - intros Hc p Hp. specialize (Hc p Hp). destruct (nth_error t (fst p)); [|discriminate].
    apply (v_eqb_spec H) in Hc. congruence.
  - intros Hc p Hp. rewrite (Hc p Hp). apply (v_eqb_spec H). reflexivity.
Qed.

(** Natural-join compatibility: shared names carry identical values. *)
Definition compatible (x y : row) : bool :=
  forallb (fun k => match lookup x k, lookup y k with
                    | Some v, Some w => v_eqb H v w
                    | _, _ => true
                    end) (dom x).

Definition compatible_den (x y : row) : Prop :=
  forall k v w, In k (dom x) -> lookup x k = Some v -> lookup y k = Some w -> v = w.

Lemma compatible_spec x y : compatible x y = true <-> compatible_den x y.
Proof.
  unfold compatible, compatible_den. rewrite forallb_forall. split.
  - intros Hc k v w Hk Ex Ey. specialize (Hc k Hk). rewrite Ex, Ey in Hc.
    apply (v_eqb_spec H). exact Hc.
  - intros Hc k Hk. destruct (lookup x k) eqn:Ex; [|reflexivity].
    destruct (lookup y k) eqn:Ey; [|reflexivity].
    apply (v_eqb_spec H). eapply Hc; eauto.
Qed.

Definition opt_eqb (a b : option V) : bool :=
  match a, b with
  | Some v, Some w => v_eqb H v w
  | None, None => true
  | _, _ => false
  end.

Lemma opt_eqb_spec a b : opt_eqb a b = true <-> a = b.
Proof.
  destruct a, b; simpl; try (split; congruence).
  rewrite (v_eqb_spec H). split; congruence.
Qed.

(** [l[F] = m[F]] (denotation.tex:23-24). *)
Definition agree (cols : list string) (x y : row) : bool :=
  forallb (fun k => opt_eqb (lookup x k) (lookup y k)) cols.

Definition agree_den (cols : list string) (x y : row) : Prop :=
  forall k, In k cols -> lookup x k = lookup y k.

Lemma agree_spec cols x y : agree cols x y = true <-> agree_den cols x y.
Proof.
  unfold agree, agree_den. rewrite forallb_forall. split.
  - intros Ha k Hk. apply opt_eqb_spec. auto.
  - intros Ha k Hk. apply opt_eqb_spec. auto.
Qed.

(** ** Executable interpreter over the named DAG *)

Definition interp_op (decls : list decl) (h : row) (L : list (string * list row)) (op : operator)
  : option (list row) :=
  match op with
  | Unit => Some [[]]
  | Rename R m C =>
      cols <- assoc decls R ;; ts <- assoc db R ;; prep <- rename_prep cols h m C ;;
      Some (dedup_rows H (flat_map (fun t =>
              if constants_hold (snd prep) t
              then match rename_row (fst prep) t with Some r => [r] | None => [] end
              else []) ts))
  | NaturalJoin l r =>
      a <- assoc L l ;; b <- assoc L r ;;
      Some (dedup_rows H (flat_map (fun x => flat_map (fun y =>
              if compatible x y then [merge x y] else []) b) a))
  | Semijoin l r =>
      a <- assoc L l ;; b <- assoc L r ;; Some (filter (fun x => existsb (compatible x) b) a)
  | Project r keep =>
      a <- assoc L r ;; Some (dedup_rows H (map (fun x => restrict x keep) a))
  | Select r eqs cs =>
      a <- assoc L r ;;
      flat_mapM (fun x =>
        b1 <- forallM (equality_holds H x) eqs ;; b2 <- forallM (constraint_holds H h x) cs ;;
        Some (if b1 && b2 then [x] else [])) a
  | Guard r e _ =>
      a <- assoc L r ;;
      flat_mapM (fun x => b <- rust_test H e (env h x) ;; Some (if b then [x] else [])) a
  | Bind r false y e _ =>
      a <- assoc L r ;;
      flat_mapM (fun x => v <- rust_value H e (env h x) ;; Some [update x y v]) a
  | Bind r true y e _ =>
      a <- assoc L r ;;
      rs <- flat_mapM (fun x => vs <- rust_iter H e (env h x) ;; Some (map (update x y) vs)) a ;;
      Some (dedup_rows H rs)
  | Union rs _ => xs <- flat_mapM (assoc L) rs ;; Some (dedup_rows H xs)
  | Anti cols l r =>
      a <- assoc L l ;; b <- assoc L r ;;
      Some (filter (fun x => negb (existsb (agree cols x) b)) a)
  | Group s keys aggs => a <- assoc L s ;; group_interp H h a keys aggs
  end.

Fixpoint interp_defs (decls : list decl) (h : row) (L : list (string * list row))
    (ds : list (string * operator)) : option (list (string * list row)) :=
  match ds with
  | [] => Some L
  | (n, op) :: ds' => rs <- interp_op decls h L op ;; interp_defs decls h ((n, rs) :: L) ds'
  end.

(** ** Relational denotation *)

Definition rel (E : list (string * (row -> Prop))) (n : string) : row -> Prop :=
  fun r => match assoc E n with Some P => P r | None => False end.

Definition den_op (decls : list decl) (h : row) (E : list (string * (row -> Prop))) (op : operator)
  : row -> Prop :=
  fun r =>
  match op with
  | Unit => r = []
  | Rename R m C =>
      exists cols ts prep, assoc decls R = Some cols /\ assoc db R = Some ts /\
        rename_prep cols h m C = Some prep /\
        exists t, In t ts /\ constants_den (snd prep) t /\ rename_row (fst prep) t = Some r
  | NaturalJoin l s =>
      exists x y, rel E l x /\ rel E s y /\ compatible_den x y /\ r = merge x y
  | Semijoin l s => rel E l r /\ exists y, rel E s y /\ compatible_den r y
  | Project s keep => exists x, rel E s x /\ r = restrict x keep
  | Select s eqs cs =>
      rel E s r /\ all_P (equality_den r) eqs /\ all_P (constraint_den H h r) cs
  | Guard s e _ => rel E s r /\ rust_test H e (env h r) = Some true
  | Bind s false y e _ =>
      exists x v, rel E s x /\ rust_value H e (env h x) = Some v /\ r = update x y v
  | Bind s true y e _ =>
      exists x vs v, rel E s x /\ rust_iter H e (env h x) = Some vs /\ In v vs /\ r = update x y v
  | Union rs _ => any_P (fun n => rel E n r) rs
  | Anti cols l s => rel E l r /\ ~ (exists y, rel E s y /\ agree_den cols r y)
  | Group s keys aggs => group_den H h (rel E s) keys aggs r
  end.

Fixpoint den_defs (decls : list decl) (h : row) (E : list (string * (row -> Prop)))
    (ds : list (string * operator)) : list (string * (row -> Prop)) :=
  match ds with
  | [] => E
  | (n, op) :: ds' => den_defs decls h ((n, den_op decls h E op) :: E) ds'
  end.

Definition answers_den (p : plan V Rust) (params : row) (t : list V) : Prop :=
  exists h, captures_eval H params (p_captures p) = Some (h, true) /\
    exists rho, rel (den_defs (p_decls p) h [] (p_defs p)) (p_output p) rho /\
      output h (p_head p) rho = Some t.

Definition answers (p : plan V Rust) (params : row) : option (list (list V)) :=
  if db_wf (p_decls p) db then
    hc <- captures_eval H params (p_captures p) ;;
    if snd hc then
      L <- interp_defs (p_decls p) (fst hc) [] (p_defs p) ;;
      rs <- assoc L (p_output p) ;;
      ts <- mapM (output (fst hc) (p_head p)) rs ;;
      Some (dedup (tuple_eqb H) ts)
    else Some []
  else None.

(** ** Interpreter = denotation *)

Definition env_rel (L : list (string * list row)) (E : list (string * (row -> Prop))) : Prop :=
  Forall2 (fun p q => fst p = fst q /\ forall r, In r (snd p) <-> snd q r) L E.

Lemma env_rel_assoc L E n a :
  env_rel L E -> assoc L n = Some a -> forall r, In r a <-> rel E n r.
Proof.
  unfold rel. intros HL. revert a. induction HL as [|[k xs] [k' P] L E [Hk HS] HL IH];
    intros a Ea r; simpl in *; [discriminate|].
  subst k'. destruct (String.eqb n k).
  - inversion Ea; subst. apply HS.
  - apply IH. exact Ea.
Qed.

Lemma in_dedup_map {A} (g : A -> row) (l : list A) r :
  In r (dedup_rows H (map g l)) <-> exists x, In x l /\ r = g x.
Proof. rewrite dedup_rows_In, in_map_iff. split; intros [x [Hx Ex]]; eauto. Qed.

Lemma guard_iff (b : bool) (P : Prop) (x r : row) :
  (b = true <-> P) -> (In r (if b then [x] else []) <-> r = x /\ P).
Proof.
  destruct b; simpl; intros Hb; split.
  - intros [<-|[]]. split; auto. apply Hb. reflexivity.
  - intros [-> _]. auto.
  - intros [].
  - intros [_ HP]. apply Hb in HP. discriminate.
Qed.

Lemma interp_op_sound decls h L E op rs :
  env_rel L E -> interp_op decls h L op = Some rs ->
  forall r, In r rs <-> den_op decls h E op r.
Proof.
  intros HL Eop r. destruct op as [|R m C|l s|l s|s keep|s eqs cs|s e sc|s [|] y e sc|ns o|cols l s|s ks ags];
    cbn [interp_op den_op] in *.
  - inversion Eop; subst. simpl. split; [intros [<-|[]]; auto|intros ->; auto].
  - apply bind_some in Eop as [cols [Ecols Eop]]. apply bind_some in Eop as [ts [Ets Eop]].
    apply bind_some in Eop as [prep [Eprep Eop]]. inversion Eop; subst.
    rewrite dedup_rows_In, in_flat_map. split.
    + intros [t [Ht Hr]]. destruct (constants_hold (snd prep) t) eqn:Ec; [|destruct Hr].
      destruct (rename_row (fst prep) t) eqn:Er; [|destruct Hr].
      destruct Hr as [<-|[]]. exists cols, ts, prep. repeat split; auto.
      exists t. split; auto. split; auto. apply constants_hold_spec. exact Ec.
    + intros [cols' [ts' [prep' [Ecols' [Ets' [Eprep' [t [Ht [Hc Er]]]]]]]]].
      rewrite Ecols in Ecols'; inversion Ecols'; subst.
      rewrite Ets in Ets'; inversion Ets'; subst.
      rewrite Eprep in Eprep'; inversion Eprep'; subst.
      exists t. split; auto. apply constants_hold_spec in Hc. rewrite Hc, Er. simpl. auto.
  - apply bind_some in Eop as [a [Ea Eop]]. apply bind_some in Eop as [b [Eb Eop]].
    inversion Eop; subst. rewrite dedup_rows_In, in_flat_map. split.
    + intros [x [Hx Hr]]. apply in_flat_map in Hr as [y [Hy Hr]].
      destruct (compatible x y) eqn:Ec; [|destruct Hr]. destruct Hr as [<-|[]].
      exists x, y. split; [apply (env_rel_assoc _ _ _ _ HL Ea); exact Hx|].
      split; [apply (env_rel_assoc _ _ _ _ HL Eb); exact Hy|].
      split; [apply compatible_spec; exact Ec|reflexivity].
    + intros [x [y [Hx [Hy [Hc ->]]]]].
      exists x. split; [apply (env_rel_assoc _ _ _ _ HL Ea); exact Hx|].
      apply in_flat_map. exists y. split; [apply (env_rel_assoc _ _ _ _ HL Eb); exact Hy|].
      apply compatible_spec in Hc. rewrite Hc. simpl. auto.
  - apply bind_some in Eop as [a [Ea Eop]]. apply bind_some in Eop as [b [Eb Eop]].
    inversion Eop; subst. rewrite filter_In, existsb_exists. split.
    + intros [Hx [y [Hy Hc]]]. split; [apply (env_rel_assoc _ _ _ _ HL Ea); exact Hx|].
      exists y. split; [apply (env_rel_assoc _ _ _ _ HL Eb); exact Hy|].
      apply compatible_spec. exact Hc.
    + intros [Hx [y [Hy Hc]]]. split; [apply (env_rel_assoc _ _ _ _ HL Ea); exact Hx|].
      exists y. split; [apply (env_rel_assoc _ _ _ _ HL Eb); exact Hy|].
      apply compatible_spec. exact Hc.
  - apply bind_some in Eop as [a [Ea Eop]]. inversion Eop; subst.
    rewrite in_dedup_map. split.
    + intros [x [Hx ->]]. exists x. split; auto. apply (env_rel_assoc _ _ _ _ HL Ea). exact Hx.
    + intros [x [Hx ->]]. exists x. split; auto. apply (env_rel_assoc _ _ _ _ HL Ea). exact Hx.
  - apply bind_some in Eop as [a [Ea Eop]].
    eapply iff_trans; [eapply (flat_mapM_spec _ (fun x r => r = x /\ all_P (equality_den r) eqs /\
                                           all_P (constraint_den H h r) cs)); [|exact Eop]|]; cycle 1.
    + split.
      * intros [x [Hx [-> HP]]]. split; auto. apply (env_rel_assoc _ _ _ _ HL Ea). exact Hx.
      * intros [Hx HP]. exists r. split; auto. apply (env_rel_assoc _ _ _ _ HL Ea). exact Hx.
    + apply Forall_forall. intros x _ ys Eys y.
      apply bind_some in Eys as [b1 [Eb1 Eys]]. apply bind_some in Eys as [b2 [Eb2 Eys]].
      inversion Eys; subst.
      assert (H1 : b1 = true <-> all_P (equality_den x) eqs).
      { eapply forallM_spec; [|exact Eb1]. apply Forall_forall. intros q _ c Ec.
        apply (equality_holds_sound H). exact Ec. }
      assert (H2 : b2 = true <-> all_P (constraint_den H h x) cs).
      { eapply forallM_spec; [|exact Eb2]. apply Forall_forall. intros q _ c Ec.
        apply (constraint_holds_sound H). exact Ec. }
      rewrite guard_iff; [|rewrite andb_true_iff, H1, H2; reflexivity].
      split; intros [-> HP]; auto.
  - apply bind_some in Eop as [a [Ea Eop]].
    eapply iff_trans; [eapply (flat_mapM_spec _ (fun x r => r = x /\ rust_test H e (env h r) = Some true)); [|exact Eop]|]; cycle 1.
    + split.
      * intros [x [Hx [-> HP]]]. split; auto. apply (env_rel_assoc _ _ _ _ HL Ea). exact Hx.
      * intros [Hx HP]. exists r. split; auto. apply (env_rel_assoc _ _ _ _ HL Ea). exact Hx.
    + apply Forall_forall. intros x _ ys Eys y.
      apply bind_some in Eys as [b [Eb Eys]]. inversion Eys; subst.
      rewrite (guard_iff b (rust_test H e (env h x) = Some true));
        [|rewrite Eb; split; [intros ->; reflexivity|intros Q; inversion Q; auto]].
      split; intros [-> HP]; auto.
  - apply bind_some in Eop as [a [Ea Eop]]. apply bind_some in Eop as [xs [Exs Eop]].
    inversion Eop; subst. rewrite dedup_rows_In.
    eapply iff_trans; [eapply (flat_mapM_spec _ (fun x r => exists vs v, rust_iter H e (env h x) = Some vs /\
                                          In v vs /\ r = update x y v)); [|exact Exs]|]; cycle 1.
    + split.
      * intros [x [Hx [vs [v [Evs [Hv ->]]]]]]. exists x, vs, v.
        split; [apply (env_rel_assoc _ _ _ _ HL Ea); exact Hx|auto].
      * intros [x [vs [v [Hx [Evs [Hv ->]]]]]]. exists x.
        split; [apply (env_rel_assoc _ _ _ _ HL Ea); exact Hx|eauto].
    + apply Forall_forall. intros x _ ys Eys z.
      apply bind_some in Eys as [vs [Evs Eys]]. inversion Eys; subst.
      rewrite in_map_iff. split.
      * intros [v [<- Hv]]. eauto.
      * intros [vs' [v [Evs' [Hv ->]]]]. rewrite Evs in Evs'. inversion Evs'; subst. eauto.
  - apply bind_some in Eop as [a [Ea Eop]].
    eapply iff_trans; [eapply (flat_mapM_spec _ (fun x r => exists v, rust_value H e (env h x) = Some v /\
                                          r = update x y v)); [|exact Eop]|]; cycle 1.
    + split.
      * intros [x [Hx [v [Ev ->]]]]. exists x, v.
        split; [apply (env_rel_assoc _ _ _ _ HL Ea); exact Hx|auto].
      * intros [x [v [Hx [Ev ->]]]]. exists x.
        split; [apply (env_rel_assoc _ _ _ _ HL Ea); exact Hx|eauto].
    + apply Forall_forall. intros x _ ys Eys z.
      apply bind_some in Eys as [v [Ev Eys]]. inversion Eys; subst. simpl. split.
      * intros [<-|[]]. eauto.
      * intros [v' [Ev' ->]]. rewrite Ev in Ev'. inversion Ev'; subst. auto.
  - apply bind_some in Eop as [xs [Exs Eop]]. inversion Eop; subst.
    rewrite dedup_rows_In.
    eapply iff_trans; [eapply (flat_mapM_spec _ (fun n r => rel E n r)); [|exact Exs]|]; cycle 1;
      [rewrite any_P_iff; tauto|].
    apply Forall_forall. intros n _ ys Eys z. apply (env_rel_assoc _ _ _ _ HL Eys).
  - apply bind_some in Eop as [a [Ea Eop]]. apply bind_some in Eop as [b [Eb Eop]].
    inversion Eop; subst. rewrite filter_In, negb_true_iff. split.
    + intros [Hx Hn]. split; [apply (env_rel_assoc _ _ _ _ HL Ea); exact Hx|].
      intros [y [Hy Hag]]. apply agree_spec in Hag.
      assert (Hex : existsb (agree cols r) b = true).
      { apply existsb_exists. exists y. split; auto. apply (env_rel_assoc _ _ _ _ HL Eb). exact Hy. }
      congruence.
    + intros [Hx Hn]. split; [apply (env_rel_assoc _ _ _ _ HL Ea); exact Hx|].
      destruct (existsb (agree cols r) b) eqn:Ex; auto. exfalso. apply Hn.
      apply existsb_exists in Ex as [y [Hy Hag]]. exists y.
      split; [apply (env_rel_assoc _ _ _ _ HL Eb); exact Hy|]. apply agree_spec. exact Hag.
  - apply bind_some in Eop as [a [Ea Eop]].
    exact (group_interp_sound H h (rel E s) a ks ags rs (env_rel_assoc _ _ _ _ HL Ea) Eop r).
Qed.

Lemma interp_defs_sound decls h ds : forall L E L',
  env_rel L E -> interp_defs decls h L ds = Some L' -> env_rel L' (den_defs decls h E ds).
Proof.
  induction ds as [|[n op] ds IH]; intros L E L' HL Eds; simpl in *.
  - inversion Eds; subst. exact HL.
  - apply bind_some in Eds as [rs [Ers Eds]]. eapply IH; [|exact Eds].
    constructor; [|exact HL]. split; [reflexivity|]. simpl.
    apply (interp_op_sound decls h L E op rs HL Ers).
Qed.

(** The executable answer set is exactly the denoted answer set whenever the
    interpreter returns. *)
Theorem answers_sound p params ts :
  answers p params = Some ts -> forall t, In t ts <-> answers_den p params t.
Proof.
  unfold answers, answers_den. intros E t.
  destruct (db_wf (p_decls p) db); [|discriminate].
  apply bind_some in E as [[h gate] [Ec E]]. simpl in E.
  destruct gate.
  - apply bind_some in E as [L [EL E]]. apply bind_some in E as [rs [Ers E]].
    apply bind_some in E as [ts' [Ets E]]. inversion E; subst.
    assert (HL := interp_defs_sound _ _ _ [] [] L (Forall2_nil _) EL).
    rewrite (dedup_In _ (tuple_eqb_sound H)), (mapM_spec _ _ _ Ets). split.
    + intros [rho [Hrho Eo]]. exists h. split; auto. exists rho. split; auto.
      apply (env_rel_assoc _ _ _ _ HL Ers). exact Hrho.
    + intros [h' [Ec' [rho [Hrho Eo]]]]. rewrite Ec in Ec'. inversion Ec'; subst.
      exists rho. split; auto. apply (env_rel_assoc _ _ _ _ HL Ers). exact Hrho.
  - inversion E; subst. simpl. split; [tauto|].
    intros [h' [Ec' _]]. rewrite Ec in Ec'. discriminate.
Qed.

End RA.
