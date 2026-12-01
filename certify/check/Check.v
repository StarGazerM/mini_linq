(** Closure check: every result below must be closed under the global
    context (no axiom, no admitted lemma).  Run by [certify/check.sh]. *)

From MiniLinq Require Import Premises Rows Relational RustFragment Certify.
From MiniLinq Require CQ RA NF Symbolic Written Validate Concrete.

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
