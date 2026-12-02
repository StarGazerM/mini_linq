(** * Validation of a real compile from its two observer payloads

    [validate_tokens cq ra] reads the [cq] payload text into a surface CQ
    program ([Text.read_cq]), normalises it with the verified normaliser
    ([SurfaceConcrete.normalize_surface]), reads the [relational_plan]
    payload text into an RA′ plan ([Text.read_ra]) and runs the verified
    validator ([Concrete.ra_validate]).  [inr reason]: a payload is outside
    the fragment (reading or normalisation); [inl None]: accepted;
    [inl (Some reason)]: rejected.

    [validate_tokens_sound]: when the pair is accepted, the two texts have
    meanings [s] (surface CQ, [Text.cq_meaning]) and [p] (RA′,
    [Text.ra_meaning]), unique by [Text.cq_meaning_unique] and
    [Text.ra_meaning_unique], and on every database of the declared widths
    and every parameter row on which the host-once captures evaluate, [p]
    has the answers of [s] ([SurfaceConcrete.ra_validate_surface_sound]:
    the verified normaliser composed with [Concrete.ra_validate_sound]). *)

From Stdlib Require Import List String.
From MiniLinq Require Import Premises Rows Relational RustFragment Surface Normalize Concrete
  SurfaceConcrete.
From MiniLinq Require CQ RA.
From MiniLinqParser Require Import Raw Text.

Local Open Scope string_scope.

Definition normalized (s : sprogram value payload) : res (CQ.program value payload) :=
  match normalize_surface s with
  | NOk q => inl q
  | NErr m => inr ("normalize: " ++ m)
  end.

Definition validate_tokens (cq ra : string) : res (option string) :=
  rbind (read_cq cq) (fun s =>
  rbind (normalized s) (fun q =>
  rbind (read_ra ra) (fun p =>
  inl (ra_validate q p)))).

Theorem validate_tokens_sound cq ra :
  validate_tokens cq ra = inl None ->
  exists s p,
    cq_meaning cq s /\ ra_meaning ra p /\
    forall db, db_wf (sinputs s) db = true ->
    forall params, (exists hf g, captures_eval concrete_host params (RA.p_captures p) = Some (hf, g)) ->
    forall t, RA.answers_den concrete_host db p params t <-> sanswers_den concrete_host db s params t.
Proof.
  unfold validate_tokens, normalized.
  destruct (read_cq cq) as [s|] eqn:C; simpl; [|discriminate].
  destruct (normalize_surface s) as [q|] eqn:N; simpl; [|discriminate].
  destruct (read_ra ra) as [p|] eqn:R; simpl; [|discriminate].
  intros E. injection E as E. exists s, p.
  split; [apply read_cq_sound; exact C|]. split; [apply read_ra_sound; exact R|].
  apply ra_validate_surface_sound. unfold ra_validate_surface. rewrite N. exact E.
Qed.
