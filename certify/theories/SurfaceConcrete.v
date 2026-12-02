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

(** [None]: accepted; [Some reason]: rejected or outside the fragment. *)
Definition ra_validate_surface (s : sprogram value payload) (p : RA.plan value payload) : option string :=
  match normalize_surface s with
  | NOk q => ra_validate q p
  | NErr m => Some (String.append "normalize: " m)
  end.

From MiniLinq Require Import NormalizeSound Validate.
From MiniLinq Require Written Symbolic.

Definition value_bool (v : value) : option bool := match v with VBool b => Some b | VInt _ => None end.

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

(** [ra_validate_surface_sound]: an accepted RA′ plan has the answers of the
    SURFACE program, on every database with the declared widths and every
    parameter row under which the plan's host-once captures evaluate. *)
Theorem ra_validate_surface_sound s p :
  ra_validate_surface s p = None ->
  forall db, db_wf (sinputs s) db = true ->
  forall params, (exists hf g, captures_eval concrete_host params (RA.p_captures p) = Some (hf, g)) ->
  forall t, RA.answers_den concrete_host db p params t <-> sanswers_den concrete_host db s params t.
Proof.
  unfold ra_validate_surface. destruct (normalize_surface s) as [q|m] eqn:En; [|discriminate].
  intros Ev db Hwf params Hc t.
  destruct (normalize_surface_sound s q En) as [Ed Hs].
  rewrite (ra_validate_sound q p Ev db) by (rewrite Ed; exact Hwf).
  apply Hs. rewrite <- (ra_validate_captures q p Ev). exact Hc.
Qed.
