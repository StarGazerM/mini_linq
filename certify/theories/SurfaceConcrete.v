(** * The verified normaliser and validator for the concrete host

    [normalize_surface] is [Normalize.normalize] for the host of
    [RustFragment.v]; a name read as a Rust payload is [PScalar (RVar x)].
    [ra_validate_surface s p] normalises the surface program [s] and runs
    [Concrete.ra_validate] on the result. *)

From Stdlib Require Import List String Bool ZArith.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational RustFragment Surface Normalize Concrete.
From MiniLinq Require CQ RA.

Definition payload_var (x : string) : payload := PScalar (RVar x).

Definition normalize_surface (s : sprogram value payload) : nres (CQ.program value payload) :=
  normalize concrete_host payload_var s.

From MiniLinq Require Import Group GroupValidate NormalizeSound Validate.
From MiniLinq Require Written Symbolic.

(** A normal form: a CQ_NF program, or a grouped one (the CQ_NF of the
    valuation tuples, the key columns and the head columns). *)
Inductive nform : Type :=
| NPlain (q : CQ.program value payload)
| NGrouped (q : CQ.program value payload) (kp : list nat) (gh : list gcol).

Definition nform_query (n : nform) : CQ.program value payload :=
  match n with NPlain q | NGrouped q _ _ => q end.

(** Its meaning: [CQ.answers_den], or the grouped answers of the tuples
    ([Group.ganswers]) when the host-once captures hold. *)
Definition nform_den (db : database value) (n : nform) (params : row value) (t : list value) : Prop :=
  match n with
  | NPlain q => CQ.answers_den concrete_host db q params t
  | NGrouped q kp gh =>
      (exists h, captures_eval concrete_host params (CQ.captures (CQ.query_of q)) = Some (h, true)) /\
      ganswers concrete_host (CQ.answers_den concrete_host db q params) kp gh t
  end.

(** The interpreter of a normal form. *)
Definition nform_answers (db : database value) (n : nform) (params : row value) : option (list (list value)) :=
  match n with
  | NPlain q => CQ.answers concrete_host db q params
  | NGrouped q kp gh =>
      match captures_eval concrete_host params (CQ.captures (CQ.query_of q)) with
      | Some (_, true) => ts <- CQ.answers concrete_host db q params ;; ginterp concrete_host ts kp gh
      | Some (_, false) => Some []
      | None => None
      end
  end.

Theorem nform_answers_sound db n params ts :
  nform_answers db n params = Some ts -> forall t, In t ts <-> nform_den db n params t.
Proof.
  destruct n as [q|q kp gh]; simpl; [apply CQ.answers_sound|].
  destruct (captures_eval concrete_host params (CQ.captures (CQ.query_of q))) as [[h [|]]|] eqn:Ec; try discriminate.
  - intros E t. apply bind_some in E as [us [Eus E]].
    rewrite (ginterp_sound concrete_host (CQ.answers_den concrete_host db q params) us kp gh ts
               (CQ.answers_sound concrete_host db q params us Eus) E t).
    split; [intros Hg; split; [exists h; reflexivity|exact Hg]|intros [_ Hg]; exact Hg].
  - intros E t. inversion E; subst. split; [intros []|]. intros [[h' Eh] _]. congruence.
Qed.

(** A CQ_NF program with a [group [valuation] by [keys] { aggs }] record
    (cq-lang-cq/src/group.rs:9-28, normal.rs:236-246), as the encoder
    writes it: the folds consume the distinct valuations, so its tuple
    columns are the valuation, then the keys and aggregate arguments outside
    it (captures, one host value each); its head names keys and aggregate
    results ([Group.out_col]).  [None]: a name outside the valuation and
    the captures, which the CQ contract rejects. *)
Definition grouped_nf (q : CQ.program value payload) (valuation keys : list string) (aggs : list aggregate)
  : option nform :=
  let args := flat_map (fun a => match snd a with Some x => [x] | None => [] end) aggs in
  let cols := (valuation ++ dedup_first valuation (keys ++ args))%list in
  match mapM (fun k => pos_of k cols) keys, mapM (out_col keys aggs cols) (CQ.head (CQ.query_of q)) with
  | Some kp, Some gh =>
      Some (NGrouped (CQ.Program (CQ.decls q) (CQ.Query cols (CQ.body (CQ.query_of q)) (CQ.captures (CQ.query_of q))))
                     kp gh)
  | _, _ => None
  end.

Definition validate_nform (n : nform) (p : RA.plan value payload) : option string :=
  match n with
  | NPlain q => ra_validate q p
  | NGrouped q kp gh => validate_grouped_reason concrete_host payload_eqb q kp gh p
  end.

(** The grouped normaliser for the concrete host, and the dispatch. *)
Definition normalize_any (s : sprogram value payload) : nres nform :=
  if sgrouped (shead (squery_of s)) then
    match normalize_g concrete_host payload_var s with
    | NOk (q, kp, gh) => NOk (NGrouped q kp gh)
    | NErr m => NErr m
    end
  else
    match normalize_surface s with
    | NOk q => NOk (NPlain q)
    | NErr m => NErr m
    end.

(** [None]: accepted; [Some reason]: rejected or outside the fragment. *)
Definition ra_validate_surface (s : sprogram value payload) (p : RA.plan value payload) : option string :=
  match normalize_any s with
  | NOk n => validate_nform n p
  | NErr m => Some (String.append "normalize: " m)
  end.

Definition value_bool (v : value) : option bool := match v with VBool b => Some b | _ => None end.

Lemma payload_var_value x s : host_value (payload_var x) s = s x.
Proof. reflexivity. Qed.

Lemma payload_var_fv x : host_fv (payload_var x) = [x].
Proof. reflexivity. Qed.

Lemma host_test_value e s : host_test e s = bind (host_value e s) value_bool.
Proof. destruct e as [e|g]; simpl; [destruct (eval_r s e) as [[]|]|]; reflexivity. Qed.

(** [normalize_surface_sound]: the normaliser for the concrete host. *)
Theorem normalize_surface_sound s q :
  normalize_surface s = NOk q ->
  CQ.decls q = sinputs s /\
  forall db params,
    (exists hf g, captures_eval concrete_host params (CQ.captures (CQ.query_of q)) = Some (hf, g)) ->
    forall t, CQ.answers_den concrete_host db q params t <-> sanswers_den concrete_host db s params t.
Proof.
  intros E. split; [apply (normalize_decls concrete_host payload_var s q E)|].
  apply (normalize_sound concrete_host payload_var value_bool concrete_free_variable_preservation
           payload_var_value payload_var_fv host_test_value s q E).
Qed.

Lemma ra_validate_captures q p : ra_validate q p = None -> RA.p_captures p = CQ.captures (CQ.query_of q).
Proof.
  unfold ra_validate, validate_reason. intros E.
  destruct (list_eqb decl_eqb (RA.p_decls p) (CQ.decls q)); cbn -[nf_equiv Written.written Symbolic.sym_plan] in E; [|discriminate].
  destruct (list_eqb (capture_eqb payload_eqb) (RA.p_captures p) (CQ.captures (CQ.query_of q))) eqn:Ec;
    cbn -[nf_equiv Written.written Symbolic.sym_plan] in E; [|discriminate].
  apply (list_eqb_sound _ (capture_eqb_sound payload_eqb payload_eqb_sound)) in Ec. exact Ec.
Qed.

Lemma validate_nform_captures n p :
  validate_nform n p = None -> RA.p_captures p = CQ.captures (CQ.query_of (nform_query n)).
Proof.
  destruct n as [q|q kp gh]; simpl; [apply ra_validate_captures|].
  intros E. exact (proj1 (validate_grouped_parts concrete_host payload_eqb payload_eqb_sound q kp gh p E)).
Qed.

(** [validate_nform_sound]: an accepted plan has the answers of the normal
    form (plain: [Concrete.ra_validate_sound]; grouped:
    [GroupValidate.validate_grouped_sound]). *)
Theorem validate_nform_sound n p :
  validate_nform n p = None ->
  forall db, db_wf (CQ.decls (nform_query n)) db = true ->
  forall params t, RA.answers_den concrete_host db p params t <-> nform_den db n params t.
Proof.
  destruct n as [q|q kp gh]; simpl; [apply ra_validate_sound|].
  intros E db Hwf params t.
  exact (validate_grouped_sound concrete_host payload_eqb db payload_eqb_sound concrete_free_variable_preservation
           q kp gh p E Hwf params t).
Qed.

Theorem normalize_any_sound s n :
  normalize_any s = NOk n ->
  CQ.decls (nform_query n) = sinputs s /\
  forall db params,
    (exists hf g, captures_eval concrete_host params (CQ.captures (CQ.query_of (nform_query n))) = Some (hf, g)) ->
    forall t, nform_den db n params t <-> sanswers_den concrete_host db s params t.
Proof.
  unfold normalize_any. destruct (sgrouped (shead (squery_of s))) eqn:Eg.
  - destruct (normalize_g concrete_host payload_var s) as [[[q kp] gh]|m] eqn:En; intros E; inversion E; subst.
    simpl. split; [apply (normalize_g_decls concrete_host payload_var s q kp gh En)|].
    intros db params Hc t.
    exact (normalize_g_sound concrete_host payload_var value_bool concrete_free_variable_preservation
             payload_var_value payload_var_fv host_test_value s q kp gh En db params Hc t).
  - destruct (normalize_surface s) as [q|m] eqn:En; intros E; inversion E; subst. simpl.
    exact (normalize_surface_sound s q En).
Qed.

(** [ra_validate_surface_sound]: an accepted RA′ plan has the answers of the
    SURFACE program, on every database with the declared widths and every
    parameter row under which the plan's host-once captures evaluate. *)
Theorem ra_validate_surface_sound s p :
  ra_validate_surface s p = None ->
  forall db, db_wf (sinputs s) db = true ->
  forall params, (exists hf g, captures_eval concrete_host params (RA.p_captures p) = Some (hf, g)) ->
  forall t, RA.answers_den concrete_host db p params t <-> sanswers_den concrete_host db s params t.
Proof.
  unfold ra_validate_surface. destruct (normalize_any s) as [n|m] eqn:En; [|discriminate].
  intros Ev db Hwf params Hc t.
  destruct (normalize_any_sound s n En) as [Ed Hs].
  rewrite (validate_nform_sound n p Ev db) by (rewrite Ed; exact Hwf).
  apply Hs. rewrite <- (validate_nform_captures n p Ev). exact Hc.
Qed.
