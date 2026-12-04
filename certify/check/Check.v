(** Closure check: every result below must be closed under the global
    context (no axiom, no admitted lemma).  Run by [certify/check.sh]. *)

From MiniLinq Require Import Premises Rows Relational RustFragment Certify.
From MiniLinq Require CQ RA NF Symbolic Written Validate Concrete.
From MiniLinq Require Surface Normalize NormalizeSound SurfaceConcrete.
From MiniLinqParser Require Grammar Text Tokens.

Print Assumptions Relational.constraint_holds_sound.
Print Assumptions CQ.atom_match_spec.
Print Assumptions CQ.neg_match_sound.
Print Assumptions CQ.item_sound.
Print Assumptions CQ.interp_body_sound.
Print Assumptions CQ.answers_sound.
Print Assumptions RA.interp_op_sound.
Print Assumptions RA.interp_defs_sound.
Print Assumptions RA.answers_sound.
Print Assumptions concrete_host.
Print Assumptions concrete_free_variable_preservation.
Print Assumptions cq_answers.
Print Assumptions ra_answers.
Print Assumptions cq_answers_sound.
Print Assumptions ra_answers_sound.
Print Assumptions NF.join_disj_sound.
Print Assumptions NF.join_disj_complete.
Print Assumptions NF.semi_disj_sound.
Print Assumptions NF.semi_disj_complete.
Print Assumptions Symbolic.sym_op_sound.
Print Assumptions Symbolic.sym_plan_sound.
Print Assumptions Written.item_den_req.
Print Assumptions Written.neg_rows.
Print Assumptions Written.item_ok_all.
Print Assumptions Written.written_sound.
Print Assumptions Validate.check_hom_sound.
Print Assumptions Validate.core_from_sound.
Print Assumptions Validate.prep_sound.
Print Assumptions Validate.nf_equiv_sound.
Print Assumptions Validate.validate_sound.
Print Assumptions Concrete.payload_eqb_sound.
Print Assumptions Concrete.ra_validate.
Print Assumptions Concrete.ra_validate_sound.
Print Assumptions Grammar.ra_text_correct.
Print Assumptions Grammar.ra_text_complete.
Print Assumptions Grammar.cq_text_correct.
Print Assumptions Grammar.cq_text_complete.
Print Assumptions Text.read_ra_sound.
Print Assumptions Text.ra_meaning_unique.
Print Assumptions Text.read_cq_sound.
Print Assumptions Text.cq_meaning_unique.
Print Assumptions Text.ra_validate_text_sound.
Print Assumptions Tokens.validate_tokens_sound.
Print Assumptions NormalizeSound.caps_fix.
Print Assumptions NormalizeSound.parse_den.
Print Assumptions NormalizeSound.sim_atom.
Print Assumptions NormalizeSound.sim_block.
Print Assumptions NormalizeSound.n_item_ok.
Print Assumptions NormalizeSound.n_top_ok.
Print Assumptions NormalizeSound.n_head_ok.
Print Assumptions NormalizeSound.normalize_sound.
Print Assumptions SurfaceConcrete.normalize_surface.
Print Assumptions SurfaceConcrete.ra_validate_surface.
Print Assumptions SurfaceConcrete.normalize_surface_sound.
Print Assumptions SurfaceConcrete.ra_validate_surface_sound.

(* IX and Physical: meaning by erasure, the stage validators and the
   four-payload token-text validator (README "Below RA′: IX and Physical"). *)
From MiniLinq Require IX Physical PhysicalValidate.
From MiniLinqParser Require PhysicalTokens.
Print Assumptions Physical.answers_sound.
Print Assumptions PhysicalValidate.plan_eqb_sound.
Print Assumptions PhysicalValidate.plan_equiv_sound.
Print Assumptions PhysicalValidate.ix_validate_sound.
Print Assumptions PhysicalValidate.physical_validate_sound.
Print Assumptions Grammar.ix_text_correct.
Print Assumptions Grammar.ix_text_complete.
Print Assumptions Grammar.physical_text_correct.
Print Assumptions Grammar.physical_text_complete.
Print Assumptions Text.read_ix_sound.
Print Assumptions Text.ix_meaning_unique.
Print Assumptions Text.read_physical_sound.
Print Assumptions Text.physical_meaning_unique.
Print Assumptions PhysicalTokens.validate_physical_tokens_sound.
From MiniLinq Require PhysicalKeys.
Print Assumptions PhysicalKeys.heading_sound_op.
Print Assumptions PhysicalKeys.heading_sound.
Print Assumptions PhysicalKeys.keyed_erasure.
Print Assumptions PhysicalValidate.physical_validate_keyed_sound.

(* Grouped heads: the meaning of count/sum/min/max (Group), the grouped
   normaliser and the grouped validator (README "Aggregation"). *)
From MiniLinq Require Group GroupValidate.
Print Assumptions Group.extremum_perm.
Print Assumptions Group.fold_group_perm.
Print Assumptions Group.group_bridge.
Print Assumptions Group.ginterp_sound.
Print Assumptions Group.group_interp_sound.
Print Assumptions NormalizeSound.normalize_with_sound.
Print Assumptions NormalizeSound.normalize_g_sound.
Print Assumptions GroupValidate.validate_grouped_sound.
Print Assumptions SurfaceConcrete.nform_answers_sound.
Print Assumptions SurfaceConcrete.validate_nform_sound.

(* Code domains (A-Domain): the codec laws are theorem premises, not axioms. *)
From MiniLinq Require Domain.
Print Assumptions Domain.translation_sound.
Print Assumptions Domain.tr_body_sound.
Print Assumptions Domain.output_sim.
Print Assumptions Domain.adom_sound.
Print Assumptions Domain.adom_captures.
Print Assumptions Domain.adom_dcaps.
Print Assumptions SurfaceConcrete.dom_step_sound.
Print Assumptions SurfaceConcrete.normalize_any.

(* Structures and Sequence at the grade boundary (README "Structures and
   Sequence"): provider, codec and printer laws are premises or the
   definition of the meaning, not axioms. *)
From MiniLinq Require Sequence SequenceValidate.
From MiniLinqParser Require SequenceTokens.
Print Assumptions SequenceValidate.map_sound.
Print Assumptions SequenceValidate.rename_scan_distinct.
Print Assumptions SequenceValidate.membership_sound.
Print Assumptions SequenceValidate.flatten_sound.
Print Assumptions SequenceValidate.group_den_sup.
Print Assumptions SequenceValidate.gstream_distinct.
Print Assumptions SequenceValidate.union_sound.
Print Assumptions SequenceValidate.build_sound.
Print Assumptions SequenceValidate.chk_sound.
Print Assumptions SequenceValidate.seq_check_sound.
Print Assumptions SequenceValidate.seq_validate_sound.
Print Assumptions Text.read_grade_sound.
Print Assumptions Text.grade_meaning_unique.
Print Assumptions SequenceTokens.base_check_sound.
Print Assumptions SequenceTokens.validate_sequence_tokens_sound.

(* Dead columns of a membership compact over a probe (README "Dead columns
   of a membership compact"): liveness proved, not trusted. *)
Print Assumptions SequenceValidate.rowfn_drop.
Print Assumptions SequenceValidate.path_view.
Print Assumptions SequenceValidate.probe_drop.
Print Assumptions SequenceValidate.memb_char.
Print Assumptions SequenceValidate.merge_drop.
Print Assumptions SequenceValidate.view_trim.
Print Assumptions SequenceValidate.group_den_sim.
Print Assumptions SequenceValidate.conj_res_sound.

(* Semi and anti steps on a map/compact row path (README "Semi and anti steps
   on a row path"): membership filters against the provider's result. *)
Print Assumptions SequenceValidate.rowfn_den.
Print Assumptions SequenceValidate.compat_drop.
Print Assumptions SequenceValidate.agree_drop.
