(** * Reading observer token text, and validating against it

    [read_ra s]: lex ([Lexer.lex]), parse with the Menhir-generated,
    MenhirLib-validated parser for [Grammar.vy] ([Grammar.ra_text]) and read
    the raw syntax into RA′ ([Raw.lower_plan]).  [inr reason] means the text
    is outside the fragment.

    Theorems:
    - [read_ra_sound]: an accepted reading is a meaning of the text in the
      sense of [ra_meaning]: the lexer's tokens, followed by end-of-input,
      have a parse tree for [ra_text] in the grammar, and the raw syntax that
      tree denotes reads as the plan.
    - [ra_meaning_unique]: a text has at most one meaning (the grammar is
      LR(1) and MenhirLib's completeness validator holds).
    - [ra_validate_text_sound]: [Concrete.ra_validate_sound] for that meaning. *)

From Stdlib Require Import List String ZArith Arith Lia Bool.
Import ListNotations.
From MenhirLib Require Main.
From MiniLinq Require Import Premises Rows Relational RustFragment Concrete.
From MiniLinq Require CQ RA Surface IX Physical Sequence.
From MiniLinqParser Require Import Raw Grammar Lexer.

Import MenhirLibParser.Inter.
Local Open Scope string_scope.
Local Open Scope bool_scope.

(** The token list followed by end-of-input forever. *)
CoFixpoint end_of_input : buffer := Buf_cons (EOF tt) end_of_input.

Fixpoint stream (l : list token) : buffer :=
  match l with
  | [] => end_of_input
  | t :: l' => Buf_cons t (stream l')
  end.

(** The parser may take [2 ^ log_fuel] steps. *)
Definition log_fuel : nat := 50.

Definition syntax_error (t : token) : string :=
  "syntax error at `" ++ token_text t ++ "`".

(** ** The parsed word is the whole token list

    The end-of-input token occurs in the grammar only as the last symbol of
    the start rules ([prod_ok], checked over every production), and the
    lexer's token list contains none ([eof_free], checked when reading).  So
    the word a successful parse consumes is the token list followed by one
    end-of-input token ([whole_word]). *)

Definition is_eof (t : Gram.terminal) : bool := match t with Gram.EOF't => true | _ => false end.

Definition eof_free (w : list token) : bool := forallb (fun t => negb (is_eof (Gram.token_term t))) w.

Definition is_start (n : Gram.nonterminal) : bool :=
  match n with
  | Gram.ra_text'nt | Gram.cq_text'nt | Gram.ix_text'nt | Gram.physical_text'nt | Gram.grade_text'nt => true
  | _ => false
  end.

Definition inner (s : Gram.symbol) : bool :=
  match s with Gram.T t => negb (is_eof t) | Gram.NT n => negb (is_start n) end.

Definition prod_ok (p : Gram.production) : bool :=
  if is_start (Gram.prod_lhs p) then
    match Gram.prod_rhs_rev p with
    | Gram.T t :: rest => is_eof t && forallb inner rest
    | _ => false
    end
  else forallb inner (Gram.prod_rhs_rev p).

Lemma all_prod_ok : forallb prod_ok MenhirLib.Alphabet.all_list = true.
Proof. vm_compute. reflexivity. Qed.

Lemma prod_ok_all p : prod_ok p = true.
Proof.
  pose proof all_prod_ok as A. rewrite forallb_forall in A.
  apply A, MenhirLib.Alphabet.all_list_forall.
Qed.

Lemma eof_free_app w1 w2 : eof_free (w1 ++ w2)%list = eof_free w1 && eof_free w2.
Proof. unfold eof_free. apply forallb_app. Qed.

Fixpoint inner_word {s w} (tree : Gram.parse_tree s w) {struct tree} :
  inner s = true -> eof_free w = true
with inner_words {ss w} (ptl : Gram.parse_tree_list ss w) {struct ptl} :
  forallb inner ss = true -> eof_free w = true.
Proof.
  - destruct tree as [tok|prod w' ptl']; simpl; intros H.
    + rewrite H. reflexivity.
    + pose proof (prod_ok_all prod) as P. unfold prod_ok in P.
      destruct (is_start (Gram.prod_lhs prod)); [discriminate|].
      exact (inner_words _ _ ptl' P).
  - destruct ptl as [|ss' wq ptlq s' wt t]; simpl; intros H.
    + reflexivity.
    + apply andb_true_iff in H as [Hs Hss].
      rewrite eof_free_app, (inner_words _ _ ptlq Hss), (inner_word _ _ t Hs). reflexivity.
Qed.

Lemma start_word n w (tree : Gram.parse_tree (Gram.NT n) w) :
  is_start n = true ->
  exists w' tok, w = (w' ++ [tok])%list /\ eof_free w' = true /\ is_eof (Gram.token_term tok) = true.
Proof.
  intros S. remember (Gram.NT n) as sym eqn:E. destruct tree as [tok|prod w' ptl]; [discriminate|].
  injection E as E. subst n. pose proof (prod_ok_all prod) as P. unfold prod_ok in P. rewrite S in P.
  remember (Gram.prod_rhs_rev prod) as ss eqn:R. clear R S.
  destruct ptl as [|ss' wq ptlq s' wt t]; [discriminate|].
  destruct s' as [term|]; [|discriminate]. apply andb_true_iff in P as [Pe Pr].
  remember (Gram.T term) as sym eqn:E. destruct t as [tok|]; [|discriminate].
  injection E as E. subst term.
  exists wq, tok. split; [reflexivity|]. split; [exact (inner_words ptlq Pr)|exact Pe].
Qed.

Lemma stream_prefix l w' tok rest :
  eof_free l = true -> eof_free w' = true -> is_eof (Gram.token_term tok) = true ->
  stream l = app_buf (w' ++ [tok])%list rest -> w' = l.
Proof.
  revert w'. induction l as [|a l IH]; intros [|t w'] Fl Fw Ft E.
  - reflexivity.
  - apply (f_equal buf_head) in E. simpl in E. subst t.
    simpl in Fw. discriminate.
  - apply (f_equal buf_head) in E. simpl in E. subst a.
    simpl in Fl. rewrite Ft in Fl. discriminate.
  - pose proof (f_equal buf_head E) as H. pose proof (f_equal buf_tail E) as T.
    simpl in H, T. subst t. simpl in Fl, Fw.
    apply andb_true_iff in Fl as [_ Fl]. apply andb_true_iff in Fw as [_ Fw].
    f_equal. exact (IH w' Fl Fw Ft T).
Qed.

Lemma eof_token tok : is_eof (Gram.token_term tok) = true -> tok = EOF tt.
Proof. destruct tok; try discriminate. destruct u. reflexivity. Qed.

(** A successful parse of [stream l] consumed exactly [l ++ [EOF]]. *)
Lemma whole_word n l word rest (tree : Gram.parse_tree (Gram.NT n) word) :
  is_start n = true -> eof_free l = true -> stream l = app_buf word rest -> word = (l ++ [EOF tt])%list%list.
Proof.
  intros S F E. destruct (start_word n word tree S) as [w' [tok [-> [Fw Ft]]]].
  rewrite (stream_prefix l w' tok rest F Fw Ft E), (eof_token tok Ft). reflexivity.
Qed.

Definition parse_ra (l : list token) : res rplan :=
  match ra_text log_fuel (stream l) with
  | Parsed_pr p _ => inl p
  | Fail_pr_full _ t => inr (syntax_error t)
  | Timeout_pr => inr "parser fuel exhausted"
  end.

Definition read_ra (s : string) : res (RA.plan value payload) :=
  match lex s with
  | None => inr "lexical error"
  | Some l => if eof_free l then rbind (parse_ra l) lower_plan else inr "end-of-input token"
  end.

(** [p] is a meaning of the token text [s]: its tokens, followed by
    end-of-input, have a parse tree for [ra_text] whose raw syntax reads as
    [p]. *)
Definition ra_meaning (s : string) (p : RA.plan value payload) : Prop :=
  exists l (tree : Gram.parse_tree (Gram.NT Gram.ra_text'nt) (l ++ [EOF tt])%list),
    lex s = Some l /\ lower_plan (Gram.pt_sem tree) = inl p.

Theorem read_ra_sound s p : read_ra s = inl p -> ra_meaning s p.
Proof.
  unfold read_ra, parse_ra. destruct (lex s) as [l|] eqn:L; [|discriminate].
  destruct (eof_free l) eqn:F; [|discriminate].
  pose proof (ra_text_correct log_fuel (stream l)) as C.
  destruct (ra_text log_fuel (stream l)) as [st t| |sem rest]; simpl; try discriminate.
  intros E. destruct C as [word [tree [B S]]].
  pose proof (whole_word _ l word rest tree eq_refl F B) as W. subst word sem.
  exists l, tree. auto.
Qed.

Lemma size_le_pow (n : nat) : (n <= Nat.pow 2 n)%nat.
Proof. apply Nat.lt_le_incl, Nat.pow_gt_lin_r. auto. Qed.

Theorem ra_meaning_unique s p1 p2 : ra_meaning s p1 -> ra_meaning s p2 -> p1 = p2.
Proof.
  intros [l1 [t1 [L1 E1]]] [l2 [t2 [L2 E2]]].
  rewrite L1 in L2. injection L2 as <-.
  set (n := (Gram.pt_size t1 + Gram.pt_size t2)%nat).
  pose proof (ra_text_complete n _ end_of_input t1) as C1.
  pose proof (ra_text_complete n _ end_of_input t2) as C2.
  assert (B1 : (Gram.pt_size t1 <= Nat.pow 2 n)%nat) by (eapply Nat.le_trans; [|apply size_le_pow]; lia).
  assert (B2 : (Gram.pt_size t2 <= Nat.pow 2 n)%nat) by (eapply Nat.le_trans; [|apply size_le_pow]; lia).
  destruct (ra_text n (app_buf (l1 ++ [EOF tt])%list end_of_input)).
  - contradiction.
  - lia.
  - destruct C1 as [H1 _], C2 as [H2 _]. rewrite <- H1 in E1. rewrite <- H2 in E2. congruence.
Qed.

(** ** The CQ surface *)

Definition parse_cq (l : list token) : res rquery :=
  match cq_text log_fuel (stream l) with
  | Parsed_pr q _ => inl q
  | Fail_pr_full _ t => inr (syntax_error t)
  | Timeout_pr => inr "parser fuel exhausted"
  end.

Definition read_cq (s : string) : res (Surface.sprogram value payload) :=
  match lex s with
  | None => inr "lexical error"
  | Some l => if eof_free l then rbind (parse_cq l) lower_query else inr "end-of-input token"
  end.

(** [q] is a meaning of the CQ token text [s] (as [ra_meaning]). *)
Definition cq_meaning (s : string) (q : Surface.sprogram value payload) : Prop :=
  exists l (tree : Gram.parse_tree (Gram.NT Gram.cq_text'nt) (l ++ [EOF tt])%list),
    lex s = Some l /\ lower_query (Gram.pt_sem tree) = inl q.

Theorem read_cq_sound s q : read_cq s = inl q -> cq_meaning s q.
Proof.
  unfold read_cq, parse_cq. destruct (lex s) as [l|] eqn:L; [|discriminate].
  destruct (eof_free l) eqn:F; [|discriminate].
  pose proof (cq_text_correct log_fuel (stream l)) as C.
  destruct (cq_text log_fuel (stream l)) as [st t| |sem rest]; simpl; try discriminate.
  intros E. destruct C as [word [tree [B S]]].
  pose proof (whole_word _ l word rest tree eq_refl F B) as W. subst word sem.
  exists l, tree. auto.
Qed.

Theorem cq_meaning_unique s q1 q2 : cq_meaning s q1 -> cq_meaning s q2 -> q1 = q2.
Proof.
  intros [l1 [t1 [L1 E1]]] [l2 [t2 [L2 E2]]].
  rewrite L1 in L2. injection L2 as <-.
  set (n := (Gram.pt_size t1 + Gram.pt_size t2)%nat).
  pose proof (cq_text_complete n _ end_of_input t1) as C1.
  pose proof (cq_text_complete n _ end_of_input t2) as C2.
  assert (B1 : (Gram.pt_size t1 <= Nat.pow 2 n)%nat) by (eapply Nat.le_trans; [|apply size_le_pow]; lia).
  assert (B2 : (Gram.pt_size t2 <= Nat.pow 2 n)%nat) by (eapply Nat.le_trans; [|apply size_le_pow]; lia).
  destruct (cq_text n (app_buf (l1 ++ [EOF tt])%list end_of_input)).
  - contradiction.
  - lia.
  - destruct C1 as [H1 _], C2 as [H2 _]. rewrite <- H1 in E1. rewrite <- H2 in E2. congruence.
Qed.

(** Validation of an RA′ token text against a CQ_NF program: [inr reason]
    when the text is out of the fragment, [inl verdict] otherwise
    ([None] accepted, [Some reason] rejected). *)
Definition ra_validate_text (q : CQ.program value payload) (s : string) : res (option string) :=
  rbind (read_ra s) (fun p => inl (ra_validate q p)).

Theorem ra_validate_text_sound q s :
  ra_validate_text q s = inl None ->
  exists p, ra_meaning s p /\
    forall db, db_wf (CQ.decls q) db = true ->
    forall params t, RA.answers_den concrete_host db p params t <-> CQ.answers_den concrete_host db q params t.
Proof.
  unfold ra_validate_text. destruct (read_ra s) as [p|m] eqn:R; simpl; [|discriminate].
  intros E. injection E as E. exists p. split.
  - apply read_ra_sound; exact R.
  - apply ra_validate_sound; exact E.
Qed.

(** ** IX and Physical ([index_requirements] and [physical] boundaries) *)

Definition parse_ix (l : list token) : res rix :=
  match ix_text log_fuel (stream l) with
  | Parsed_pr x _ => inl x
  | Fail_pr_full _ t => inr (syntax_error t)
  | Timeout_pr => inr "parser fuel exhausted"
  end.

Definition read_ix (s : string) : res (IX.program value payload) :=
  match lex s with
  | None => inr "lexical error"
  | Some l => if eof_free l then rbind (parse_ix l) lower_ix else inr "end-of-input token"
  end.

(** [x] is a meaning of the IX token text [s] (as [ra_meaning]). *)
Definition ix_meaning (s : string) (x : IX.program value payload) : Prop :=
  exists l (tree : Gram.parse_tree (Gram.NT Gram.ix_text'nt) (l ++ [EOF tt])%list),
    lex s = Some l /\ lower_ix (Gram.pt_sem tree) = inl x.

Theorem read_ix_sound s x : read_ix s = inl x -> ix_meaning s x.
Proof.
  unfold read_ix, parse_ix. destruct (lex s) as [l|] eqn:L; [|discriminate].
  destruct (eof_free l) eqn:F; [|discriminate].
  pose proof (ix_text_correct log_fuel (stream l)) as C.
  destruct (ix_text log_fuel (stream l)) as [st t| |sem rest]; simpl; try discriminate.
  intros E. destruct C as [word [tree [B S]]].
  pose proof (whole_word _ l word rest tree eq_refl F B) as W. subst word sem.
  exists l, tree. auto.
Qed.

Theorem ix_meaning_unique s x1 x2 : ix_meaning s x1 -> ix_meaning s x2 -> x1 = x2.
Proof.
  intros [l1 [t1 [L1 E1]]] [l2 [t2 [L2 E2]]].
  rewrite L1 in L2. injection L2 as <-.
  set (n := (Gram.pt_size t1 + Gram.pt_size t2)%nat).
  pose proof (ix_text_complete n _ end_of_input t1) as C1.
  pose proof (ix_text_complete n _ end_of_input t2) as C2.
  assert (B1 : (Gram.pt_size t1 <= Nat.pow 2 n)%nat) by (eapply Nat.le_trans; [|apply size_le_pow]; lia).
  assert (B2 : (Gram.pt_size t2 <= Nat.pow 2 n)%nat) by (eapply Nat.le_trans; [|apply size_le_pow]; lia).
  destruct (ix_text n (app_buf (l1 ++ [EOF tt])%list end_of_input)).
  - contradiction.
  - lia.
  - destruct C1 as [H1 _], C2 as [H2 _]. rewrite <- H1 in E1. rewrite <- H2 in E2. congruence.
Qed.

Definition parse_physical (l : list token) : res rphys :=
  match physical_text log_fuel (stream l) with
  | Parsed_pr x _ => inl x
  | Fail_pr_full _ t => inr (syntax_error t)
  | Timeout_pr => inr "parser fuel exhausted"
  end.

Definition read_physical (s : string) : res (Physical.program value payload) :=
  match lex s with
  | None => inr "lexical error"
  | Some l => if eof_free l then rbind (parse_physical l) lower_physical else inr "end-of-input token"
  end.

(** [e] is a meaning of the Physical token text [s] (as [ra_meaning]). *)
Definition physical_meaning (s : string) (e : Physical.program value payload) : Prop :=
  exists l (tree : Gram.parse_tree (Gram.NT Gram.physical_text'nt) (l ++ [EOF tt])%list),
    lex s = Some l /\ lower_physical (Gram.pt_sem tree) = inl e.

Theorem read_physical_sound s e : read_physical s = inl e -> physical_meaning s e.
Proof.
  unfold read_physical, parse_physical. destruct (lex s) as [l|] eqn:L; [|discriminate].
  destruct (eof_free l) eqn:F; [|discriminate].
  pose proof (physical_text_correct log_fuel (stream l)) as C.
  destruct (physical_text log_fuel (stream l)) as [st t| |sem rest]; simpl; try discriminate.
  intros E. destruct C as [word [tree [B S]]].
  pose proof (whole_word _ l word rest tree eq_refl F B) as W. subst word sem.
  exists l, tree. auto.
Qed.

Theorem physical_meaning_unique s e1 e2 : physical_meaning s e1 -> physical_meaning s e2 -> e1 = e2.
Proof.
  intros [l1 [t1 [L1 E1]]] [l2 [t2 [L2 E2]]].
  rewrite L1 in L2. injection L2 as <-.
  set (n := (Gram.pt_size t1 + Gram.pt_size t2)%nat).
  pose proof (physical_text_complete n _ end_of_input t1) as C1.
  pose proof (physical_text_complete n _ end_of_input t2) as C2.
  assert (B1 : (Gram.pt_size t1 <= Nat.pow 2 n)%nat) by (eapply Nat.le_trans; [|apply size_le_pow]; lia).
  assert (B2 : (Gram.pt_size t2 <= Nat.pow 2 n)%nat) by (eapply Nat.le_trans; [|apply size_le_pow]; lia).
  destruct (physical_text n (app_buf (l1 ++ [EOF tt])%list end_of_input)).
  - contradiction.
  - lia.
  - destruct C1 as [H1 _], C2 as [H2 _]. rewrite <- H1 in E1. rewrite <- H2 in E2. congruence.
Qed.


(** ** The graded Sequence stack ([grade] boundary) *)

Definition parse_grade (l : list token) : res rgrade :=
  match grade_text log_fuel (stream l) with
  | Parsed_pr x _ => inl x
  | Fail_pr_full _ t => inr (syntax_error t)
  | Timeout_pr => inr "parser fuel exhausted"
  end.

Definition read_grade (s : string) : res (Physical.program value payload * Sequence.sfacts * Sequence.sprogram) :=
  match lex s with
  | None => inr "lexical error"
  | Some l => if eof_free l then rbind (parse_grade l) lower_grade else inr "end-of-input token"
  end.

(** [g] is a meaning of the stack's token text [s]. *)
Definition grade_meaning (s : string) (g : Physical.program value payload * Sequence.sfacts * Sequence.sprogram) : Prop :=
  exists l (tree : Gram.parse_tree (Gram.NT Gram.grade_text'nt) (l ++ [EOF tt])%list),
    lex s = Some l /\ lower_grade (Gram.pt_sem tree) = inl g.

Theorem read_grade_sound s g : read_grade s = inl g -> grade_meaning s g.
Proof.
  unfold read_grade, parse_grade. destruct (lex s) as [l|] eqn:L; [|discriminate].
  destruct (eof_free l) eqn:F; [|discriminate].
  pose proof (grade_text_correct log_fuel (stream l)) as C.
  destruct (grade_text log_fuel (stream l)) as [st t| |sem rest]; simpl; try discriminate.
  intros E. destruct C as [word [tree [B S]]].
  pose proof (whole_word _ l word rest tree eq_refl F B) as W. subst word sem.
  exists l, tree. auto.
Qed.

Theorem grade_meaning_unique s g1 g2 : grade_meaning s g1 -> grade_meaning s g2 -> g1 = g2.
Proof.
  intros [l1 [t1 [L1 E1]]] [l2 [t2 [L2 E2]]].
  rewrite L1 in L2. injection L2 as <-.
  set (n := (Gram.pt_size t1 + Gram.pt_size t2)%nat).
  pose proof (grade_text_complete n _ end_of_input t1) as C1.
  pose proof (grade_text_complete n _ end_of_input t2) as C2.
  assert (B1 : (Gram.pt_size t1 <= Nat.pow 2 n)%nat) by (eapply Nat.le_trans; [|apply size_le_pow]; lia).
  assert (B2 : (Gram.pt_size t2 <= Nat.pow 2 n)%nat) by (eapply Nat.le_trans; [|apply size_le_pow]; lia).
  destruct (grade_text n (app_buf (l1 ++ [EOF tt])%list end_of_input)).
  - contradiction.
  - lia.
  - destruct C1 as [H1 _], C2 as [H2 _]. rewrite <- H1 in E1. rewrite <- H2 in E2. congruence.
Qed.
