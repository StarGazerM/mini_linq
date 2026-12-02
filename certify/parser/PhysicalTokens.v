(** * Validation of a real compile down to Physical, from its observer payloads

    [validate_physical_tokens cq ra ix ph] reads the four payload texts of
    one queue: the [cq], [relational_plan], [index_requirements] and
    [physical] boundaries ([Text.read_cq], [read_ra], [read_ix],
    [read_physical]), then validates each stage against the one above it:

    - RA′ against the normalised surface CQ ([Concrete.ra_validate], as
      [Tokens.validate_tokens]);
    - IX against that RA′ plan ([PhysicalValidate.ix_validate]: the IX
      program's RA′ program, ir_ix.tex:32);
    - Physical against the IX program's RA′ program
      ([PhysicalValidate.physical_validate]: through its erasure,
      ir_physical.tex:335-341), the program the lowering received
      (passes/cq-physical-lowering/src/lib.rs:52-163).

    [inr reason]: a payload is outside the fragment; [inl None]: accepted;
    [inl (Some reason)]: rejected, the reason naming the stage.

    [validate_physical_tokens_sound]: when accepted, the four texts have
    meanings [s], [p], [x], [e] (unique by [Text.*_meaning_unique]) and, on
    every database of the declared widths and every parameter row on which
    the host-once captures evaluate, the RA′, IX and Physical programs all
    have the answers of the surface CQ [s]; for Physical both in its erasure
    meaning and in the keyed reading of probe/merge/semi
    ([PhysicalKeys.keyed_answers_den]). *)

From Stdlib Require Import List String.
From MiniLinq Require Import Premises Rows Relational RustFragment Surface Normalize Concrete
  SurfaceConcrete PhysicalValidate.
From MiniLinq Require CQ RA IX Physical PhysicalKeys.
From MiniLinqParser Require Import Raw Text Tokens.

Local Open Scope string_scope.

(** The stage named in an out-of-fragment or rejection reason. *)
Definition tagged {A} (stage : string) (r : res A) : res A :=
  match r with inl a => inl a | inr m => inr (stage ++ ": " ++ m) end.

Definition stage_reason (stage : string) (r : option string) : option string :=
  match r with None => None | Some m => Some (stage ++ ": " ++ m) end.

Definition validate_physical_tokens (cq ra ix ph : string) : res (option string) :=
  rbind (tagged "cq" (read_cq cq)) (fun s =>
  rbind (tagged "cq" (normalized s)) (fun q =>
  rbind (tagged "relational_plan" (read_ra ra)) (fun p =>
  rbind (tagged "index_requirements" (read_ix ix)) (fun x =>
  rbind (tagged "physical" (read_physical ph)) (fun e =>
  inl (match validate_nform q p with
       | Some m => Some ("relational_plan: " ++ m)
       | None =>
           match ix_validate p x with
           | Some m => Some ("index_requirements: " ++ m)
           | None => stage_reason "physical" (physical_validate (IX.ix_plan x) e)
           end
       end)))))).

Lemma tagged_inl {A} stage (r : res A) a : tagged stage r = inl a -> r = inl a.
Proof. destruct r; simpl; congruence. Qed.

Theorem validate_physical_tokens_sound cq ra ix ph :
  validate_physical_tokens cq ra ix ph = inl None ->
  exists s p x e,
    cq_meaning cq s /\ ra_meaning ra p /\ ix_meaning ix x /\ physical_meaning ph e /\
    forall db, db_wf (sinputs s) db = true ->
    forall params, (exists hf g, captures_eval concrete_host params (RA.p_captures p) = Some (hf, g)) ->
    forall t,
      (RA.answers_den concrete_host db p params t <-> sanswers_den concrete_host db s params t) /\
      (IX.answers_den concrete_host db x params t <-> sanswers_den concrete_host db s params t) /\
      (Physical.answers_den concrete_host db e params t <-> sanswers_den concrete_host db s params t) /\
      (PhysicalKeys.keyed_answers_den concrete_host db e params t <-> sanswers_den concrete_host db s params t).
Proof.
  unfold validate_physical_tokens, normalized.
  destruct (tagged "cq" (read_cq cq)) as [s|] eqn:C; simpl; [|discriminate].
  apply tagged_inl in C.
  destruct (normalize_any s) as [q|] eqn:N; simpl; [|discriminate].
  destruct (tagged "relational_plan" (read_ra ra)) as [p|] eqn:R; simpl; [|discriminate].
  apply tagged_inl in R.
  destruct (tagged "index_requirements" (read_ix ix)) as [x|] eqn:X; simpl; [|discriminate].
  apply tagged_inl in X.
  destruct (tagged "physical" (read_physical ph)) as [e|] eqn:P; simpl; [|discriminate].
  apply tagged_inl in P.
  destruct (validate_nform q p) as [m|] eqn:Ea; [discriminate|].
  destruct (ix_validate p x) as [m|] eqn:Ex; [discriminate|].
  destruct (physical_validate (IX.ix_plan x) e) as [m|] eqn:Ee; [discriminate|].
  intros _. exists s, p, x, e.
  split; [apply read_cq_sound; exact C|]. split; [apply read_ra_sound; exact R|].
  split; [apply read_ix_sound; exact X|]. split; [apply read_physical_sound; exact P|].
  intros db Hwf params Hcap t.
  assert (Hra : RA.answers_den concrete_host db p params t <-> sanswers_den concrete_host db s params t).
  { apply (ra_validate_surface_sound s p); auto. unfold ra_validate_surface. rewrite N. exact Ea. }
  assert (Hix : IX.answers_den concrete_host db x params t <-> RA.answers_den concrete_host db p params t)
    by exact (ix_validate_sound p x Ex db params t).
  assert (Hph : Physical.answers_den concrete_host db e params t <-> IX.answers_den concrete_host db x params t)
    by exact (physical_validate_sound (IX.ix_plan x) e Ee db params t).
  assert (Hk : PhysicalKeys.keyed_answers_den concrete_host db e params t <-> IX.answers_den concrete_host db x params t)
    by exact (physical_validate_keyed_sound (IX.ix_plan x) e Ee db params t).
  split; [exact Hra|]. split; [rewrite Hix; exact Hra|].
  split; [rewrite Hph, Hix; exact Hra|rewrite Hk, Hix; exact Hra].
Qed.
