(** Every gpu-cert theorem is closed under the global context. *)
From MiniLinqGpuCert Require Import Index Fast RunCheck.
Print Assumptions Index.bucket_index.
Print Assumptions Index.fdedup_eq.
Print Assumptions Fast.fast_op_eq.
Print Assumptions Fast.fast_group_eq.
Print Assumptions Fast.fast_answers_eq.
Print Assumptions Fast.fast_answers_sound.
Print Assumptions RunCheck.answers_same_sound.
Print Assumptions RunCheck.tuples_nodupb_sound.
Print Assumptions RunCheck.db_sets_b_sound.
Print Assumptions RunCheck.check_run_sound.
