(** * The run certificate checker

    A GPU run's certificate is: the [grade] text of the stage it executed
    (the Sequence carrier's stack [realization { physical { E } structures
    { S } sequence { Q } }]), the stored database [db] the stage read, the
    parameter row [params] of the run (the host's capture inputs, including
    the codes of its code-domain captures), and the answer list [printed]
    the GPU published.

    [check_run] reads the [grade] text with the verified reader
    ([Text.read_grade]), validates the Sequence program against its Physical
    program ([SequenceValidate.seq_validate]), checks that every stored
    relation is a set, re-evaluates the Physical program on [db] with the
    fast interpreter ([Fast.fast_answers], equal to [RA.answers]) and compares
    the two answer lists as sets, both ways, so a missing row and an extra
    row are both rejections.  Unless Physical records [consumer canonical],
    the printed list must also be duplicate-free (D1).

    [check_run_sound]: on acceptance, the printed list has exactly the
    elements of the Physical meaning on [db] and [params], and it has the
    same elements as every list the graded Sequence program may print
    ([Sequence.seq_answers]) on that database: the printed answer equals the
    certified Sequence meaning.  The theorem has no premise on the database:
    the set premise [db_sets] and the widths [db_wf] are checked. *)

From Stdlib Require Import List String Ascii Bool ZArith NArith PArith.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational RustFragment Group Sequence SequenceValidate.
From MiniLinq Require RA Physical.
From MiniLinqParser Require Import Raw Text.
From MiniLinqGpuCert Require Import Index Fast.

Local Open Scope string_scope.

(** ** The concrete hash *)

Definition char_bits (c : ascii) : list bool := pbits W (N.succ_pos (N_of_ascii c)).

Fixpoint str_bits (s : string) : list bool :=
  match s with
  | EmptyString => [true]
  | String c s' => xorb_list (char_bits c) (rot (str_bits s'))
  end.

Fixpoint vbits (v : value) : list bool :=
  match v with
  | VInt Z0 => []
  | VInt (Zpos p) => pbits W p
  | VInt (Zneg p) => rot (pbits W p)
  | VBool b => [b; true]
  | VNone => [false; false; true]
  | VSome v' => rot (rot (vbits v'))
  | VStr s => str_bits s
  | VChar s => rot (str_bits s)
  end.

Notation H := concrete_host.

(** ** Sets of tuples *)

Definition tkey_c : list value -> positive := tkey vbits.

Definition tuples_nodupb (l : list (list value)) : bool :=
  Nat.eqb (List.length (fdedup_tuples H vbits l)) (List.length l).

Lemma dedup_length {A} (eqb : A -> A -> bool) l : (List.length (dedup eqb l) <= List.length l)%nat.
Proof.
  induction l as [|x l IH]; simpl; auto. destruct (existsb (eqb x) l); simpl; Lia.lia.
Qed.

Lemma tuples_nodupb_sound l : tuples_nodupb l = true -> NoDup l.
Proof.
  unfold tuples_nodupb. rewrite fdedup_tuples_eq, Nat.eqb_eq.
  induction l as [|x l IH]; simpl; intros E; [constructor|].
  destruct (existsb (tuple_eqb H x) l) eqn:Ex.
  - pose proof (dedup_length (tuple_eqb H) l). Lia.lia.
  - injection E as E. constructor; [|exact (IH E)]. intros Hx.
    assert (existsb (tuple_eqb H x) l = true).
    { apply existsb_exists. exists x. split; auto. apply tuple_eqb_iff'. reflexivity. }
    congruence.
Qed.

Definition member (m : PM.t (list (list value))) (t : list value) : bool :=
  existsb (tuple_eqb H t) (bucket m (tkey_c t)).

Lemma member_index l t : member (index tkey_c l) t = true <-> In t l.
Proof.
  unfold member. rewrite existsb_bucket.
  - rewrite existsb_exists. split.
    + intros [y [Hy E]]. apply tuple_eqb_iff' in E. subst. exact Hy.
    + intros Ht. exists t. split; auto. apply tuple_eqb_iff'. reflexivity.
  - intros y _ E. apply tuple_eqb_iff' in E. subst. reflexivity.
Qed.

Definition answers_same (a b : list (list value)) : bool :=
  let ma := index tkey_c a in
  let mb := index tkey_c b in
  forallb (member mb) a && forallb (member ma) b.

Lemma answers_same_sound a b : answers_same a b = true -> forall t, In t a <-> In t b.
Proof.
  unfold answers_same. rewrite andb_true_iff, !forallb_forall. intros [Ha Hb] t. split.
  - intros Ht. apply (member_index b t). apply Ha. exact Ht.
  - intros Ht. apply (member_index a t). apply Hb. exact Ht.
Qed.

Definition db_sets_b (db : database value) : bool := forallb (fun p => tuples_nodupb (snd p)) db.

Lemma assoc_in {A} (l : list (string * A)) x a : assoc l x = Some a -> In (x, a) l.
Proof.
  induction l as [|[y b] l IH]; simpl; [discriminate|].
  destruct (String.eqb_spec x y) as [<-|_]; [intros E; injection E as <-; auto|auto].
Qed.

Lemma db_sets_b_sound db : db_sets_b db = true -> db_sets db.
Proof.
  unfold db_sets_b, db_sets. rewrite forallb_forall. intros Hd R ts E.
  apply tuples_nodupb_sound. exact (Hd (R, ts) (assoc_in db R ts E)).
Qed.

(** ** The checker *)

Definition evaluate (P : Physical.program value payload) (db : database value) (params : row value)
  : option (list (list value)) :=
  fast_answers H db vbits (Physical.erase P) params.

Definition check_run (gr : string) (db : database value) (params : row value)
    (printed : list (list value)) : res (option string) :=
  match read_grade gr with
  | inr m => inr m
  | inl g =>
      let '(P, F, Q) := g in
      inl (match seq_validate H P F Q with
           | Some m => Some ("sequence: " ++ m)
           | None =>
               if negb (db_sets_b db) then Some "a stored relation repeats a tuple (db_sets)"
               else match evaluate P db params with
                    | None => Some "the reference evaluation left the fragment's premises (widths, captures or Rust payloads)"
                    | Some ts =>
                        if negb (answers_same ts printed) then Some "the printed answers differ from the Sequence meaning"
                        else if Physical.ph_consumer_canonical P || tuples_nodupb printed then None
                        else Some "the printed answers repeat a tuple (D1)"
                    end
           end)
  end.

Theorem check_run_sound gr db params printed :
  check_run gr db params printed = inl None ->
  exists P F Q,
    grade_meaning gr (P, F, Q) /\ db_sets db /\ db_wf (Physical.ph_decls P) db = true /\
    (forall t, In t printed <-> Physical.answers_den H db P params t) /\
    (Physical.ph_consumer_canonical P = false -> NoDup printed) /\
    (forall ts, seq_answers H db P F Q params ts -> forall t, In t ts <-> In t printed).
Proof.
  unfold check_run. destruct (read_grade gr) as [[[P F] Q]|m] eqn:Eg; [|discriminate].
  destruct (seq_validate H P F Q) as [m|] eqn:Es; [discriminate|].
  destruct (db_sets_b db) eqn:Ed; [|discriminate]. cbn [negb].
  destruct (evaluate P db params) as [ts|] eqn:Ev; [|discriminate].
  destruct (answers_same ts printed) eqn:Ess; [|discriminate]. cbn [negb].
  destruct (Physical.ph_consumer_canonical P || tuples_nodupb printed) eqn:Eu; [|discriminate]. intros _.
  assert (Wf : db_wf (Physical.ph_decls P) db = true).
  { unfold evaluate, fast_answers in Ev. cbn [Physical.erase RA.p_decls] in Ev.
    destruct (db_wf (Physical.ph_decls P) db); [reflexivity|discriminate]. }
  assert (Sets := db_sets_b_sound db Ed).
  assert (Ans : forall t, In t printed <-> Physical.answers_den H db P params t).
  { intros t. rewrite <- (answers_same_sound ts printed Ess t).
    exact (fast_answers_sound H db vbits (Physical.erase P) params ts Ev t). }
  exists P, F, Q. split; [exact (read_grade_sound gr _ Eg)|]. split; [exact Sets|]. split; [exact Wf|].
  split; [exact Ans|]. split.
  - intros Hc. rewrite Hc in Eu. apply tuples_nodupb_sound. exact Eu.
  - intros us Hus t.
    destruct (seq_validate_sound H concrete_free_variable_preservation P F Q Es db params us Sets Wf Hus)
      as [Hin _].
    rewrite Hin, Ans. reflexivity.
Qed.
