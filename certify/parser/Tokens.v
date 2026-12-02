(** * Validation of a real compile from its two observer payloads

    [validate_tokens cq ra] reads the [cq] payload text into a surface CQ
    program ([Text.read_cq]), normalises it with the verified normaliser
    ([SurfaceConcrete.normalize_any]: plain or grouped), reads the [relational_plan]
    payload text into an RA′ plan ([Text.read_ra]) and runs the verified
    validator ([Concrete.ra_validate]).  [inr reason]: a payload is outside
    the fragment (reading or normalisation); [inl None]: accepted;
    [inl (Some reason)]: rejected.

    [validate_tokens_sound]: when the pair is accepted, the two texts have
    meanings [s] (surface CQ, [Text.cq_meaning]) and [p] (RA′,
    [Text.ra_meaning]), unique by [Text.cq_meaning_unique] and
    [Text.ra_meaning_unique], and for every codec satisfying the trusted
    laws ([Domain.codec_laws]), every logical database [L] of the declared
    widths stored as [S] ([Domain.stored], through the declared code domains
    [sdoms s]) and every parameter row on which the host-once captures
    evaluate with that codec's codes ([SurfaceConcrete.host_codec]), [p] run
    over [S] has exactly the encodings of the answers of [s] over [L]
    ([SurfaceConcrete.ra_validate_surface_sound]: the verified normaliser
    and A-Domain composed with [Concrete.ra_validate_sound]).  Without code
    domains the encoding is the identity and [S] holds the tuples of [L]. *)

From Stdlib Require Import List String.
From MiniLinq Require Import Premises Rows Relational RustFragment Surface Normalize Concrete
  Domain SurfaceConcrete.
From MiniLinq Require CQ RA.
From MiniLinqParser Require Import Raw Text.

Local Open Scope string_scope.

Definition normalized (s : sprogram value payload) : res nform :=
  match normalize_any s with
  | NOk (n, _) => inl n
  | NErr m => inr ("normalize: " ++ m)
  end.

Definition validate_tokens (cq ra : string) : res (option string) :=
  rbind (read_cq cq) (fun s =>
  rbind (normalized s) (fun n =>
  rbind (read_ra ra) (fun p =>
  inl (validate_nform n p)))).

Theorem validate_tokens_sound cq ra :
  validate_tokens cq ra = inl None ->
  exists s p,
    cq_meaning cq s /\ ra_meaning ra p /\
    forall C, codec_laws concrete_host C ->
    forall L S, db_wf (sinputs s) L = true -> stored C (sdoms s) (sinputs s) L S ->
    forall params, (exists hf g, captures_eval concrete_host params (RA.p_captures p) = Some (hf, g)) ->
    host_codec C (RA.p_captures p) params ->
    forall t, RA.answers_den concrete_host S p params t <->
              exists t', sanswers_den concrete_host L s params t' /\ enct C (surface_out_doms s) t' t.
Proof.
  unfold validate_tokens, normalized.
  destruct (read_cq cq) as [s|] eqn:C; simpl; [|discriminate].
  destruct (normalize_any s) as [[q od]|] eqn:N; simpl; [|discriminate].
  destruct (read_ra ra) as [p|] eqn:R; simpl; [|discriminate].
  intros E. injection E as E. exists s, p.
  split; [apply read_cq_sound; exact C|]. split; [apply read_ra_sound; exact R|].
  apply ra_validate_surface_sound. unfold ra_validate_surface. rewrite N. exact E.
Qed.
