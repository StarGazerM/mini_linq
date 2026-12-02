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
From MiniLinq Require Written Symbolic NF.
From MiniLinq Require Import Domain.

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

(** A-Domain on the normal form ([Domain.adom]): a code-domain capture is the
    payload [PDomain k D f t] (RustFragment.v); its operand's Rust spelling
    is [value_literal] for a literal.  The concrete side condition
    [dom_slot_free]: the captures bind distinct names, none of them the host
    slot of a domain capture. *)
Definition dom_slot_free (caps : list (capture value payload)) (D : list string) : bool :=
  nodupb (flat_map cap_binder caps) && forallb (fun b => negb (mem b (map dslot D))) (flat_map cap_binder caps).

Definition dom_step (s : sprogram value payload) (q0 : CQ.program value payload)
  : nres (CQ.program value payload * list (option string)) :=
  let '(names, m, n) := normalize_info concrete_host payload_var s in
  r <-- adom concrete_host payload_var PDomain value_literal (sdoms s) names m n q0 ;;;
  let '(q1, od, dcs) := r in
  _ <-- nguard (dom_slot_free (CQ.captures (CQ.query_of q1)) (map dcap_name dcs))
               "a capture binder repeats or is a domain slot" ;;;
  NOk (q1, od).

Definition all_plain (od : list (option string)) : bool :=
  forallb (fun o => match o with None => true | Some _ => false end) od.

(** The normaliser for the concrete host, then A-Domain: the normal form
    over stored codes, and the code domain of each answer column. *)
Definition normalize_any (s : sprogram value payload) : nres (nform * list (option string)) :=
  if sgrouped (shead (squery_of s)) then
    match normalize_g concrete_host payload_var s with
    | NOk (q, kp, gh) =>
        r <-- dom_step s q ;;;
        _ <-- nguard (all_plain (snd r)) "a grouped query over code-domain variables" ;;;
        NOk (NGrouped (fst r) kp gh, map (fun _ => None) gh)
    | NErr m => NErr m
    end
  else
    match normalize_surface s with
    | NOk q => r <-- dom_step s q ;;; NOk (NPlain (fst r), snd r)
    | NErr m => NErr m
    end.

(** [None]: accepted; [Some reason]: rejected or outside the fragment. *)
Definition ra_validate_surface (s : sprogram value payload) (p : RA.plan value payload) : option string :=
  match normalize_any s with
  | NOk (n, _) => validate_nform n p
  | NErr m => Some (String.append "normalize: " m)
  end.

(** The code domains of the answer columns of [s] ([None] everywhere when
    no answer column is coded). *)
Definition surface_out_doms (s : sprogram value payload) : list (option string) :=
  match normalize_any s with NOk (_, od) => od | NErr _ => [] end.

(** The codec premise: in the run, the host's code of each domain capture
    [domain k : T in [id] (D) = f(t)] (the value at [dslot k], RustFragment.v)
    is [f]'s code of [t]'s value in the codec [C]. *)
Definition host_codec (C : codec value) (caps : list (capture value payload)) (params : row value) : Prop :=
  forall hf g, captures_eval concrete_host params caps = Some (hf, g) ->
  forall k d f e, In (CapLet k (PDomain k d f e)) caps ->
  exists v c, host_value e (lookup hf) = Some v /\ c_code C d f v = Some c /\ lookup params (dslot k) = Some c.

Definition value_bool (v : value) : option bool := match v with VBool b => Some b | _ => None end.

Lemma payload_var_value x s : host_value (payload_var x) s = s x.
Proof. reflexivity. Qed.

Lemma payload_var_fv x : host_fv (payload_var x) = [x].
Proof. reflexivity. Qed.

Lemma host_test_value e s : host_test e s = bind (host_value e s) value_bool.
Proof. destruct e as [e|g|k d f t]; simpl; [destruct (eval_r s e) as [[]|]| |destruct (s (dslot k)) as [[]|]]; reflexivity. Qed.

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

(** ** The code-domain step for the concrete host *)

Lemma caps_unbound (cs : list (capture value payload)) : forall h hf g x,
  captures_eval concrete_host h cs = Some (hf, g) -> ~ In x (flat_map cap_binder cs) -> lookup hf x = lookup h x.
Proof.
  induction cs as [|[y e|e] cs IH]; intros h hf g x E Hx; cbn [captures_eval flat_map cap_binder] in *.
  - inversion E. reflexivity.
  - apply bind_some in E as [v [_ E]]. rewrite (IH _ _ _ x E) by (intros C; apply Hx; right; exact C).
    rewrite NF.lookup_update. destruct (String.eqb x y) eqn:Ex; [|reflexivity].
    apply String.eqb_eq in Ex. subst. exfalso. apply Hx. left. reflexivity.
  - apply bind_some in E as [b [_ E]]. apply bind_some in E as [[h2 g2] [E2 E]]. inversion E; subst.
    exact (IH _ _ _ x E2 Hx).
Qed.

(** A domain capture binds its host slot's value. *)
Lemma caps_slot (cs : list (capture value payload)) : forall h hf g k d f e,
  captures_eval concrete_host h cs = Some (hf, g) -> NoDup (flat_map cap_binder cs) ->
  ~ In (dslot k) (flat_map cap_binder cs) -> In (CapLet k (PDomain k d f e)) cs ->
  lookup hf k = lookup h (dslot k).
Proof.
  induction cs as [|[y e0|e0] cs IH]; intros h hf g k d f e E Nd Ns Hin; cbn [captures_eval flat_map cap_binder] in *.
  - destruct Hin.
  - apply bind_some in E as [v [Ev E]]. inversion Nd as [|? ? Ny Nd']; subst.
    destruct Hin as [Eq|Hin].
    + inversion Eq; subst. cbn [rust_value concrete_host host_value] in Ev.
      rewrite (caps_unbound _ _ _ _ k E Ny), NF.lookup_update, String.eqb_refl. symmetry. exact Ev.
    + rewrite (IH _ _ _ k d f e E Nd' (fun C => Ns (or_intror C)) Hin). rewrite NF.lookup_update.
      destruct (String.eqb (dslot k) y) eqn:Ey; [|reflexivity].
      apply String.eqb_eq in Ey. exfalso. apply Ns. left. symmetry. exact Ey.
  - apply bind_some in E as [b [_ E]]. apply bind_some in E as [[h2 g2] [E2 E]]. inversion E; subst.
    destruct Hin as [Eq|Hin]; [discriminate|]. exact (IH _ _ _ k d f e E2 Nd Ns Hin).
Qed.

(** A codec with no present value satisfies the laws vacuously. *)
Definition no_codec : codec value := Codec (fun _ _ => False) (fun _ _ _ => None).

Lemma no_codec_laws : codec_laws concrete_host no_codec.
Proof. split; [|split]; intros d x v cx w []. Qed.

Lemma enct_plain (C : codec value) ods t' t :
  all_plain ods = true -> (enct C ods t' t <-> t = t').
Proof.
  revert ods t. induction t' as [|a t' IH]; intros ods [|b t] P; cbn [enct]; try (split; [tauto|discriminate]).
  - tauto.
  - assert (Ph : encv C (hd None ods) a b <-> b = a).
    { destruct ods as [|[d|] ods]; cbn [hd encv]; [tauto|discriminate|tauto]. }
    assert (Pt : all_plain (tl ods) = true) by (destruct ods as [|o ods]; [reflexivity|simpl in P; apply andb_true_iff in P; tauto]).
    rewrite Ph, (IH (tl ods) t Pt). split; [intros [-> ->]; reflexivity|intros E; inversion E; auto].
Qed.

Lemma enct_len (C : codec value) ods t' t : enct C ods t' t -> List.length t = List.length t'.
Proof. revert ods t. induction t' as [|a t' IH]; intros ods [|b t]; cbn [enct]; try tauto. intros [_ E]. simpl. f_equal. eauto. Qed.

(** A stored database has the declared widths when its logical one has. *)
Lemma stored_wf (C : codec value) dm decls L S :
  stored C dm decls L S -> db_wf decls L = true -> db_wf decls S = true.
Proof.
  unfold db_wf. intros Hst Hw. rewrite forallb_forall in Hw |- *. intros d Hd. specialize (Hw d Hd).
  destruct (Hst (fst d) (in_map _ _ _ Hd)) as [tsL [tsS [EL [ES [HS _]]]]]. rewrite EL in Hw. rewrite ES.
  rewrite forallb_forall in Hw |- *. intros u Hu. destruct (HS u Hu) as [u' [Hu' Et]].
  rewrite (enct_len _ _ _ _ Et). exact (Hw u' Hu').
Qed.

Theorem dom_step_sound s q0 q1 od :
  dom_step s q0 = NOk (q1, od) ->
  CQ.decls q1 = CQ.decls q0 /\
  (forall params h1 g, captures_eval concrete_host params (CQ.captures (CQ.query_of q1)) = Some (h1, g) ->
     exists h0, captures_eval concrete_host params (CQ.captures (CQ.query_of q0)) = Some (h0, g)) /\
  forall C, codec_laws concrete_host C ->
  forall L S, stored C (sdoms s) (CQ.decls q0) L S ->
  forall params h1 g, captures_eval concrete_host params (CQ.captures (CQ.query_of q1)) = Some (h1, g) ->
  host_codec C (CQ.captures (CQ.query_of q1)) params ->
  forall t, CQ.answers_den concrete_host S q1 params t <->
            exists t', CQ.answers_den concrete_host L q0 params t' /\ enct C od t' t.
Proof.
  unfold dom_step. destruct (normalize_info concrete_host payload_var s) as [[N0 m] n].
  intros E. nbn E r Er. destruct r as [[q1' od'] dcs]. cbv beta iota in E. nbn E u G. inversion E; subst q1' od'.
  apply nguard_ok, andb_true_iff in G as [Gn Gs]. apply nodupb_NoDup in Gn.
  split; [exact (proj1 (adom_sound concrete_host payload_var PDomain value_literal no_codec
                          concrete_free_variable_preservation payload_var_value no_codec_laws _ _ _ _ _ _ _ _ Er))|].
  split; [exact (adom_captures concrete_host payload_var PDomain value_literal concrete_free_variable_preservation _ _ _ _ _ _ _ _ Er)|].
  intros C HC L S Hst params h1 g Ecap Hcod.
  apply (proj2 (adom_sound concrete_host payload_var PDomain value_literal C
                  concrete_free_variable_preservation payload_var_value HC _ _ _ _ _ _ _ _ Er) L S Hst params h1 g Ecap).
  intros k d f t Hin.
  destruct (adom_dcaps concrete_host payload_var PDomain value_literal _ _ _ _ _ _ _ _ Er k d f t Hin) as [e [Ee Hk]].
  destruct (Hcod h1 g Ecap k d f e Hk) as [v [c [Ev [Ec Es]]]].
  exists v, c. split; [|split; [exact Ec|]].
  - destruct t as [x|w|e']; cbn [operand_payload] in Ee; [discriminate| |inversion Ee; subst; exact Ev].
    destruct (value_literal w) as [e'|] eqn:Ew; [|discriminate]. inversion Ee; subst e'.
    rewrite (value_literal_value w e (lookup h1) Ew) in Ev. exact Ev.
  - rewrite <- Es. apply (caps_slot _ params h1 g k d f e Ecap Gn); [|exact Hk].
    intros Hb. rewrite forallb_forall in Gs. specialize (Gs _ Hb). apply negb_true_iff, mem_false in Gs.
    apply Gs. apply in_map. apply in_map_iff. exists (k, d, f, t). split; [reflexivity|exact Hin].
Qed.

(** ** Soundness against the surface program

    [ra_validate_surface_sound]: an accepted RA′ plan, run over the STORED
    database [S] (codes at the code-domain columns), returns exactly the
    encodings of the answers of the SURFACE program over the LOGICAL
    database [L] that [S] stores, for every codec satisfying the trusted
    laws ([Domain.codec_laws]) and every run whose domain captures evaluate
    to that codec's codes ([host_codec]), whose captures evaluate, and whose
    logical database has the declared widths.  A program without code
    domains has [surface_out_doms s] all [None], so [enct] is equality, and
    [stored] says that [S] and [L] hold the same tuples. *)
Theorem ra_validate_surface_sound s p :
  ra_validate_surface s p = None ->
  forall C, codec_laws concrete_host C ->
  forall L S, db_wf (sinputs s) L = true -> stored C (sdoms s) (sinputs s) L S ->
  forall params, (exists hf g, captures_eval concrete_host params (RA.p_captures p) = Some (hf, g)) ->
  host_codec C (RA.p_captures p) params ->
  forall t, RA.answers_den concrete_host S p params t <->
            exists t', sanswers_den concrete_host L s params t' /\ enct C (surface_out_doms s) t' t.
Proof.
  unfold ra_validate_surface, surface_out_doms. destruct (normalize_any s) as [[n od]|m] eqn:En; [|discriminate].
  intros Ev C HC L S HwL Hst params [h1 [g Ecap]] Hcod t.
  rewrite (validate_nform_captures n p Ev) in Ecap, Hcod.
  unfold normalize_any in En. destruct (sgrouped (shead (squery_of s))) eqn:Eg.
  - destruct (normalize_g concrete_host payload_var s) as [[[q0 kp] gh]|m] eqn:Eng; [|discriminate].
    nbn En r Er. nbn En u G. inversion En; subst n od. destruct r as [q1 od1]. apply nguard_ok in G. simpl in *.
    assert (Ed0 := normalize_g_decls concrete_host payload_var s q0 kp gh Eng).
    destruct (dom_step_sound s q0 q1 od1 Er) as [Ed [Hcaps Hdom]].
    rewrite Ed0 in Ed. rewrite <- Ed0 in Hst.
    assert (HwS : db_wf (CQ.decls q1) S = true) by (rewrite Ed, <- Ed0; exact (stored_wf C _ _ _ _ Hst ltac:(rewrite Ed0; exact HwL))).
    rewrite (validate_nform_sound (NGrouped q1 kp gh) p Ev S HwS params t). simpl.
    assert (Same : forall w, CQ.answers_den concrete_host S q1 params w <-> CQ.answers_den concrete_host L q0 params w).
    { intros w. rewrite (Hdom C HC L S Hst params h1 g Ecap Hcod w).
      split; [intros [w' [Hw Et]]; rewrite (enct_plain C od1 w' w G) in Et; subst; exact Hw|
              intros Hw; exists w; split; [exact Hw|apply (enct_plain C od1 w w G); reflexivity]]. }
    destruct (Hcaps params h1 g Ecap) as [h0 Ecap0].
    assert (Gate : (exists h, captures_eval concrete_host params (CQ.captures (CQ.query_of q1)) = Some (h, true)) <->
                   (exists h, captures_eval concrete_host params (CQ.captures (CQ.query_of q0)) = Some (h, true))).
    { split; intros [h Eh].
      - rewrite Ecap in Eh. injection Eh as -> ->. exists h0. exact Ecap0.
      - rewrite Ecap0 in Eh. injection Eh as -> ->. exists h1. exact Ecap. }
    rewrite Gate, (ganswers_ext concrete_host _ _ kp gh t Same).
    rewrite (normalize_g_sound concrete_host payload_var value_bool concrete_free_variable_preservation
               payload_var_value payload_var_fv host_test_value s q0 kp gh Eng L params (ex_intro _ h0 (ex_intro _ g Ecap0)) t).
    assert (P : all_plain (map (fun _ : gcol => @None string) gh) = true)
      by (clear; induction gh as [|c gh IH]; [reflexivity|exact IH]).
    split; [intros Hs; exists t; split; [exact Hs|apply (enct_plain C _ t t P); reflexivity]|].
    intros [t' [Hs Et]]. rewrite (enct_plain C _ t' t P) in Et. subst. exact Hs.
  - destruct (normalize_surface s) as [q0|m] eqn:Ens; [|discriminate].
    nbn En r Er. inversion En; subst n od. destruct r as [q1 od1]. simpl in *.
    destruct (normalize_surface_sound s q0 Ens) as [Ed0 Hns].
    destruct (dom_step_sound s q0 q1 od1 Er) as [Ed [Hcaps Hdom]].
    rewrite <- Ed0 in Hst, HwL.
    assert (HwS : db_wf (CQ.decls q1) S = true) by (rewrite Ed; exact (stored_wf C _ _ _ _ Hst HwL)).
    rewrite (validate_nform_sound (NPlain q1) p Ev S HwS params t). simpl.
    rewrite (Hdom C HC L S Hst params h1 g Ecap Hcod t).
    destruct (Hcaps params h1 g Ecap) as [h0 Ecap0].
    split; intros [t' [Ht Et]]; exists t'; split; auto;
      apply (Hns L params (ex_intro _ h0 (ex_intro _ g Ecap0)) t'); exact Ht.
Qed.
