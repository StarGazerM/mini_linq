(** * Validation of a real compile down to the graded Sequence program

    [validate_sequence_tokens cq ra ix ph grade] reads the five observer
    payloads of one queue: the [cq], [relational_plan], [index_requirements],
    [physical] and [grade] boundaries.  The [grade] payload is the Sequence
    carrier's complete stack [realization { physical { E } structures { S }
    sequence { Q } }] ([Text.read_grade]).  It validates

    - RA′, IX and Physical as [PhysicalTokens.validate_physical_tokens];
    - Structures ([base_check]): the stack's Physical program [E] is the
      observed [physical] payload up to the one change a Structures pass may
      make, [pipe] to [let] on a host rename (catalog retention,
      languages/cq-lang-structures/src/lib.rs:1814-1822, 1859-1956).  The
      meaning of a Structures program is that of its Physical program
      (ir_structures.tex:736-740), and modes are erased
      (ir_physical.tex:335-341);
    - Sequence ([SequenceValidate.seq_validate]) against [E] and the
      canonical references of [S].

    [validate_sequence_tokens_sound]: for every lawful codec, every logical
    database stored as a database of sets with the declared widths, and
    every parameter row on which the captures evaluate with the codec's
    codes, every answer list the graded program prints
    ([Sequence.seq_answers]) has exactly the encodings of the surface CQ's
    answers as its elements, and has no duplicates unless the Physical
    program records [consumer canonical] (CTX-Consumer). *)

From Stdlib Require Import List String Bool.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational RustFragment Surface Normalize Concrete
  Domain SurfaceConcrete PhysicalValidate Sequence SequenceValidate.
From MiniLinq Require CQ RA IX Physical PhysicalKeys.
From MiniLinqParser Require Import Raw Text Tokens PhysicalTokens.

Local Open Scope string_scope.

(** ** Structures: the base Physical program *)

Definition mode_eqb (a b : Physical.mode) : bool :=
  match a, b with
  | Physical.Pipe, Physical.Pipe | Physical.Let, Physical.Let | Physical.Exists, Physical.Exists => true
  | _, _ => false
  end.

Definition is_rename (op : Physical.operator value payload) : bool :=
  match op with Physical.PRename _ _ _ => true | _ => false end.

(** Same name and canon flag; the same mode, or [pipe] observed and [let]
    retained on a host rename. *)
Definition def_ok (o e : Physical.definition value payload) : bool :=
  String.eqb (Physical.d_name o) (Physical.d_name e) && Bool.eqb (Physical.d_canon o) (Physical.d_canon e) &&
  (mode_eqb (Physical.d_mode o) (Physical.d_mode e) ||
   (mode_eqb (Physical.d_mode o) Physical.Pipe && mode_eqb (Physical.d_mode e) Physical.Let && is_rename (Physical.d_op e))).

Fixpoint defs_ok (os es : list (Physical.definition value payload)) : bool :=
  match os, es with
  | [], [] => true
  | o :: os', e :: es' => def_ok o e && defs_ok os' es'
  | _, _ => false
  end.

Definition base_check (obs env : Physical.program value payload) : option string :=
  if plan_eqb concrete_host payload_eqb (Physical.erase obs) (Physical.erase env)
     && defs_ok (Physical.ph_defs obs) (Physical.ph_defs env)
     && Bool.eqb (Physical.ph_consumer_canonical obs) (Physical.ph_consumer_canonical env)
     && Bool.eqb (Physical.ph_return_canon obs) (Physical.ph_return_canon env)
     && Bool.eqb (Physical.ph_return_dedup obs) (Physical.ph_return_dedup env)
  then None
  else Some "the stack's Physical program is not the observed physical boundary (up to pipe to let on host renames)".

Lemma base_check_sound obs env :
  base_check obs env = None ->
  (forall db params t, Physical.answers_den concrete_host db env params t <-> Physical.answers_den concrete_host db obs params t) /\
  Physical.ph_consumer_canonical env = Physical.ph_consumer_canonical obs.
Proof.
  unfold base_check.
  destruct (plan_eqb concrete_host payload_eqb (Physical.erase obs) (Physical.erase env)) eqn:Ep; [|discriminate].
  destruct (Bool.eqb (Physical.ph_consumer_canonical obs) (Physical.ph_consumer_canonical env)) eqn:Ec;
    [|rewrite !andb_false_r; discriminate].
  intros _. apply (plan_eqb_sound concrete_host payload_eqb payload_eqb_sound) in Ep.
  apply Bool.eqb_prop in Ec. split; [|symmetry; exact Ec].
  intros db params t. unfold Physical.answers_den. rewrite Ep. reflexivity.
Qed.

(** ** The five payloads *)

Definition validate_sequence_tokens (cq ra ix ph gr : string) : res (option string) :=
  rbind (validate_physical_tokens cq ra ix ph) (fun r =>
  match r with
  | Some m => inl (Some m)
  | None =>
      rbind (tagged "physical" (read_physical ph)) (fun e =>
      rbind (tagged "grade" (read_grade gr)) (fun g =>
      let '(pe, F, Q) := g in
      inl (match base_check e pe with
           | Some m => Some ("structures: " ++ m)
           | None => stage_reason "sequence" (seq_validate concrete_host pe F Q)
           end)))
  end).

Theorem validate_sequence_tokens_sound cq ra ix ph gr :
  validate_sequence_tokens cq ra ix ph gr = inl None ->
  exists s p x e pe F Q,
    cq_meaning cq s /\ ra_meaning ra p /\ ix_meaning ix x /\ physical_meaning ph e /\
    grade_meaning gr (pe, F, Q) /\
    forall C, codec_laws concrete_host C ->
    forall L S, db_wf (sinputs s) L = true -> stored C (sdoms s) (sinputs s) L S ->
    db_sets S -> db_wf (Physical.ph_decls pe) S = true ->
    forall params, (exists hf g, captures_eval concrete_host params (RA.p_captures p) = Some (hf, g)) ->
    host_codec C (RA.p_captures p) params ->
    forall ts, seq_answers concrete_host S pe F Q params ts ->
      (forall t, In t ts <-> surface_answers C L s params t) /\
      (Physical.ph_consumer_canonical pe = false -> NoDup ts).
Proof.
  unfold validate_sequence_tokens.
  destruct (validate_physical_tokens cq ra ix ph) as [[m|]|m] eqn:Vp; simpl; try discriminate.
  destruct (tagged "physical" (read_physical ph)) as [e|] eqn:Pe; simpl; [|discriminate].
  apply tagged_inl in Pe.
  destruct (tagged "grade" (read_grade gr)) as [[[pe F] Q]|] eqn:Ge; simpl; [|discriminate].
  apply tagged_inl in Ge.
  destruct (base_check e pe) as [m|] eqn:Eb; [discriminate|].
  destruct (seq_validate concrete_host pe F Q) as [m|] eqn:Es; [discriminate|]. intros _.
  destruct (validate_physical_tokens_sound cq ra ix ph Vp) as [s [p [x [e' [Ms [Mp [Mx [Me Hall]]]]]]]].
  pose proof (physical_meaning_unique ph e e' (read_physical_sound ph e Pe) Me) as <-.
  exists s, p, x, e, pe, F, Q. split; [exact Ms|]. split; [exact Mp|]. split; [exact Mx|]. split; [exact Me|].
  split; [exact (read_grade_sound gr _ Ge)|].
  intros C HC L S Hwf Hst Sets Wf params Hcap Hcod ts Ans.
  destruct (base_check_sound e pe Eb) as [Eq Cc].
  destruct (seq_validate_sound concrete_host concrete_free_variable_preservation pe F Q Es S params ts Sets Wf Ans) as [In NoD].
  split; [|exact NoD].
  intros t. rewrite In, Eq. exact (proj1 (proj2 (proj2 (Hall C HC L S Hwf Hst params Hcap Hcod t)))).
Qed.
