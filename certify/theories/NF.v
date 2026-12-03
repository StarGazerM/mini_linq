(** * Normal forms: unions of conjunctive views with opaque Rust and negation

    A normal form [N : list disj] denotes a union.  A disjunct
    [Disj atoms conds head] denotes the rows [r] for which some valuation
    [s : string -> option V] of its normal-form variables satisfies every
    atom and condition, defines every heading variable, and gives
    [lookup r x = s v] when [head] maps the output name [x] to [v]
    (and [None] when [x] is not in the heading).

    - An atom [R {i -> v} {j = c}] reads one tuple of [R]: column [i] is the
      value of [v], column [j] is the host-once value of the term [c].
    - Conditions: variable identity ([CEq]), literal identity ([CLit]),
      definedness ([CDef]), a relational constraint over variables ([CCons]),
      opaque Rust guards, lets and generators keyed by payload and by the
      source of each free variable (a variable or the host: [CTest], [CLet],
      [CFor]), and negation of a closed normal form agreeing with named
      columns ([CNeg]).

    Normal forms are the meeting point of [Symbolic.v] (RA′ to NF),
    [Written.v] (CQ_NF to RA′) and [Validate.v] (NF comparison).  Every
    semantic statement is up to row equivalence [req] (same [lookup]): RA′
    rows are association lists whose order is not observable. *)

From Stdlib Require Import List String Bool Ascii.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational.

Inductive src : Type := SVar (v : string) | SHost.

Record atom (V Rust : Type) : Type := Atom {
  a_rel : string;
  a_args : list (nat * string);
  a_consts : list (nat * term V Rust);
}.
Arguments Atom {V Rust} a_rel a_args a_consts.
Arguments a_rel {V Rust} _.
Arguments a_args {V Rust} _.
Arguments a_consts {V Rust} _.

Inductive cond (V Rust : Type) : Type :=
| CEq (x y : string)
| CLit (x : string) (c : V)
| CDef (x : string)
| CCons (c : constraint V Rust)
| CTest (e : Rust) (env : list (string * src))
| CLet (x : string) (e : Rust) (env : list (string * src))
| CFor (x : string) (e : Rust) (env : list (string * src))
| CNeg (n : list (disj V Rust)) (pairs : list (string * option string))
with disj (V Rust : Type) : Type :=
| Disj (atoms : list (atom V Rust)) (conds : list (cond V Rust)) (head : list (string * string)).
Arguments CEq {V Rust} x y.
Arguments CLit {V Rust} x c.
Arguments CDef {V Rust} x.
Arguments CCons {V Rust} c.
Arguments CTest {V Rust} e env.
Arguments CLet {V Rust} x e env.
Arguments CFor {V Rust} x e env.
Arguments CNeg {V Rust} n pairs.
Arguments Disj {V Rust} atoms conds head.

Definition d_atoms {V Rust} (D : disj V Rust) : list (atom V Rust) := match D with Disj a _ _ => a end.
Definition d_conds {V Rust} (D : disj V Rust) : list (cond V Rust) := match D with Disj _ c _ => c end.
Definition d_head {V Rust} (D : disj V Rust) : list (string * string) := match D with Disj _ _ h => h end.

(** Row equivalence: rows with the same [lookup]. *)
Definition req {V} (r s : row V) : Prop := forall x, lookup r x = lookup s x.

Lemma req_refl {V} (r : row V) : req r r.
Proof. intros x. reflexivity. Qed.
Lemma req_sym {V} (r s : row V) : req r s -> req s r.
Proof. intros E x. symmetry. apply E. Qed.
Lemma req_trans {V} (r s t : row V) : req r s -> req s t -> req r t.
Proof. intros E1 E2 x. rewrite E1. apply E2. Qed.

(** ** Generic row lemmas *)

Lemma lookup_in_dom {V} (r : row V) x : In x (dom r) <-> lookup r x <> None.
Proof.
  induction r as [|[y v] r IH]; simpl; [split; [tauto|intros H; apply H; reflexivity]|].
  destruct (String.eqb x y) eqn:E.
  - apply String.eqb_eq in E. subst. split; [discriminate|auto].
  - apply String.eqb_neq in E. rewrite <- IH. split; [intros [->|H]; [congruence|auto]|auto].
Qed.

Lemma lookup_update {V} (r : row V) x v y :
  lookup (update r x v) y = if String.eqb y x then Some v else lookup r y.
Proof.
  unfold update. simpl. destruct (String.eqb y x) eqn:E; auto.
  induction r as [|[z w] r IH]; simpl; auto.
  destruct (String.eqb x z) eqn:Exz; simpl.
  - apply String.eqb_eq in Exz. subst. rewrite E. exact IH.
  - destruct (String.eqb y z); auto.
Qed.

Lemma lookup_restrict {V} (r : row V) keep x :
  lookup (restrict r keep) x = if mem x keep then lookup r x else None.
Proof.
  induction r as [|[y v] r IH]; simpl; [destruct (mem x keep); auto|].
  destruct (mem y keep) eqn:Ey; simpl.
  - destruct (String.eqb x y) eqn:E; [|exact IH].
    apply String.eqb_eq in E. subst. rewrite Ey. reflexivity.
  - rewrite IH. destruct (String.eqb x y) eqn:E; auto.
    apply String.eqb_eq in E. subst. rewrite Ey. reflexivity.
Qed.

Lemma lookup_app {V} (l m : row V) x :
  lookup (l ++ m) x = match lookup l x with Some v => Some v | None => lookup m x end.
Proof. induction l as [|[y a] l IH]; simpl; auto. destruct (String.eqb x y); auto. Qed.

Lemma lookup_filter_dom {V} (l m : row V) x :
  lookup (filter (fun p => negb (mem (fst p) (dom l))) m) x =
  if mem x (dom l) then None else lookup m x.
Proof.
  induction m as [|[y a] m IH]; simpl; [destruct (mem x (dom l)); auto|].
  destruct (mem y (dom l)) eqn:Ey; simpl.
  - rewrite IH. destruct (String.eqb x y) eqn:E; auto.
    apply String.eqb_eq in E. subst. rewrite Ey. reflexivity.
  - destruct (String.eqb x y) eqn:E; [|exact IH].
    apply String.eqb_eq in E. subst. rewrite Ey. reflexivity.
Qed.

Lemma lookup_merge {V} (l m : row V) x :
  lookup (merge l m) x = match lookup l x with Some v => Some v | None => lookup m x end.
Proof.
  unfold merge. rewrite lookup_app, lookup_filter_dom.
  destruct (lookup l x) eqn:E; auto.
  destruct (mem x (dom l)) eqn:Em; auto.
  apply mem_In, lookup_in_dom in Em. contradiction.
Qed.

Lemma lookup_merge_l {V} (l m : row V) x v :
  lookup l x = Some v -> lookup (merge l m) x = Some v.
Proof. intros E. rewrite lookup_merge, E. reflexivity. Qed.

Lemma assoc_app {A} (l m : list (string * A)) x :
  assoc (l ++ m) x = match assoc l x with Some a => Some a | None => assoc m x end.
Proof. induction l as [|[y a] l IH]; simpl; auto. destruct (String.eqb x y); auto. Qed.

Lemma assoc_map_snd {A B} (f : A -> B) (l : list (string * A)) x :
  assoc (map (fun p => (fst p, f (snd p))) l) x = option_map f (assoc l x).
Proof. induction l as [|[y a] l IH]; simpl; auto. destruct (String.eqb x y); auto. Qed.

Lemma assoc_filter_fst {A} (keep : list string) (l : list (string * A)) x :
  assoc (filter (fun p => mem (fst p) keep) l) x = if mem x keep then assoc l x else None.
Proof.
  induction l as [|[y a] l IH]; simpl; [destruct (mem x keep); auto|].
  destruct (mem y keep) eqn:Ey; simpl.
  - destruct (String.eqb x y) eqn:E; [|exact IH].
    apply String.eqb_eq in E. subst. rewrite Ey. reflexivity.
  - rewrite IH. destruct (String.eqb x y) eqn:E; auto.
    apply String.eqb_eq in E. subst. rewrite Ey. reflexivity.
Qed.

Lemma assoc_in {A} (l : list (string * A)) x a : assoc l x = Some a -> In (x, a) l.
Proof.
  induction l as [|[y b] l IH]; simpl; [discriminate|].
  destruct (String.eqb x y) eqn:E; [intros H; inversion H; subst; apply String.eqb_eq in E; subst; auto|].
  intros H. right. auto.
Qed.

Lemma assoc_none {A} (l : list (string * A)) x : assoc l x = None -> ~ In x (map fst l).
Proof.
  induction l as [|[y b] l IH]; simpl; [auto|].
  destruct (String.eqb x y) eqn:E; [discriminate|].
  apply String.eqb_neq in E. intros H [->|Hin]; [congruence|]. apply (IH H Hin).
Qed.

Lemma assoc_some_in {A} (l : list (string * A)) x : In x (map fst l) -> exists a, assoc l x = Some a.
Proof.
  intros Hin. destruct (assoc l x) eqn:E; eauto. apply assoc_none in E. contradiction.
Qed.

(** Rows built from a valuation over a heading: [lookup (mkrow hd s) x = hlook hd s x]. *)
Definition obind {V} (o : option string) (s : string -> option V) : option V :=
  match o with Some v => s v | None => None end.

Definition hlook {V} (hd : list (string * string)) (s : string -> option V) (x : string) : option V :=
  obind (assoc hd x) s.

Definition mkrow {V} (hd : list (string * string)) (s : string -> option V) : row V :=
  flat_map (fun x => match hlook hd s x with Some v => [(x, v)] | None => [] end) (map fst hd).

Lemma mkrow_lookup {V} hd (s : string -> option V) x : lookup (mkrow hd s) x = hlook hd s x.
Proof.
  unfold mkrow.
  assert (G : forall names, (forall y, In y names -> In y (map fst hd)) ->
            lookup (flat_map (fun x => match hlook hd s x with Some v => [(x, v)] | None => [] end) names) x =
            if existsb (String.eqb x) names then hlook hd s x else None).
  { induction names as [|y names IH]; simpl; intros Hn; auto.
    destruct (hlook hd s y) eqn:Ey; simpl.
    - destruct (String.eqb x y) eqn:E; simpl.
      + apply String.eqb_eq in E. subst. auto.
      + apply IH. auto.
    - destruct (String.eqb x y) eqn:E; simpl.
      + apply String.eqb_eq in E. subst. rewrite Ey.
        rewrite IH; auto. destruct (existsb _ names); auto.
      + apply IH. auto. }
  rewrite G; auto. destruct (existsb (String.eqb x) (map fst hd)) eqn:E; auto.
  unfold hlook. destruct (assoc hd x) eqn:Ea; auto.
  apply assoc_in in Ea. exfalso.
  assert (Hin : In x (map fst hd)) by (apply in_map_iff; exists (x, s0); auto).
  assert (existsb (String.eqb x) (map fst hd) = true).
  { apply existsb_exists. exists x. split; auto. apply String.eqb_refl. }
  congruence.
Qed.

(** ** Variable tags: disjoint renaming apart *)

Definition tag (c : ascii) (v : string) : string := String c v.

Definition combine2 {V} (s0 s1 : string -> option V) : string -> option V :=
  fun w => match w with
           | String c w' => if Ascii.eqb c "0"%char then s0 w' else if Ascii.eqb c "1"%char then s1 w' else None
           | EmptyString => None
           end.

Definition untag {V} (c : ascii) (s : string -> option V) : string -> option V :=
  fun w => match w with String c' w' => if Ascii.eqb c c' then s w' else None | EmptyString => None end.

Lemma combine2_0 {V} (s0 s1 : string -> option V) v : combine2 s0 s1 (tag "0" v) = s0 v.
Proof. reflexivity. Qed.
Lemma combine2_1 {V} (s0 s1 : string -> option V) v : combine2 s0 s1 (tag "1" v) = s1 v.
Proof. reflexivity. Qed.
Lemma untag_tag {V} c (s : string -> option V) v : untag c s (tag c v) = s v.
Proof. unfold untag, tag. rewrite Ascii.eqb_refl. reflexivity. Qed.

Section NF.
Context {V Rust : Type} (H : Host V Rust) (db : database V) (h : row V).
Hypothesis Hfvp : FreeVariablePreservation H.

Notation row := (row V).
Notation val := (string -> option V).
Notation atom := (atom V Rust).
Notation cond := (cond V Rust).
Notation disj := (disj V Rust).

Definition hdef (hd : list (string * string)) (s : val) : Prop :=
  forall p, In p hd -> s (snd p) <> None.

Definition envf (s : val) (env : list (string * src)) : string -> option V :=
  fun n => match assoc env n with
           | Some (SVar v) => s v
           | Some SHost => lookup h n
           | None => None
           end.

Definition tval (s : val) (t : term V Rust) : option V :=
  match t with
  | TVar x => s x
  | TLit v => Some v
  | TClosed e => rust_value H e (lookup h)
  end.

Fixpoint cden (s : val) (c : constraint V Rust) : Prop :=
  match c with
  | Compare l op r => exists a b, tval s l = Some a /\ tval s r = Some b /\ cmp_den H op a b
  | Between t lo hi =>
      exists a l u, tval s t = Some a /\ tval s lo = Some l /\ tval s hi = Some u /\
               v_leb H l a = true /\ v_leb H a u = true
  | Member t lits => exists a, tval s t = Some a /\ exists v, In v lits /\ a = v
  | Or bs => any_P (all_P (cden s)) bs
  end.

Definition atom_sat (s : val) (A : atom) : Prop :=
  exists ts, assoc db (a_rel A) = Some ts /\ exists t, In t ts /\
    (forall p, In p (a_args A) -> exists w, nth_error t (fst p) = Some w /\ s (snd p) = Some w) /\
    (forall p, In p (a_consts A) -> exists w, term_value H h [] (snd p) = Some w /\ nth_error t (fst p) = Some w).

Definition pairs_agree (s : val) (pairs : list (string * option string)) (y : row) : Prop :=
  forall k o, In (k, o) pairs -> lookup y k = obind o s.

Fixpoint cond_sat (s : val) (c : cond) {struct c} : Prop :=
  match c with
  | CEq x y => s x = s y
  | CLit x v => s x = Some v
  | CDef x => s x <> None
  | CCons k => cden s k
  | CTest e env => rust_test H e (envf s env) = Some true
  | CLet x e env => exists w, rust_value H e (envf s env) = Some w /\ s x = Some w
  | CFor x e env => exists vs w, rust_iter H e (envf s env) = Some vs /\ In w vs /\ s x = Some w
  | CNeg n pairs => ~ (exists y, any_P (fun D => disj_den D y) n /\ pairs_agree s pairs y)
  end
with disj_den (D : disj) (y : row) {struct D} : Prop :=
  match D with
  | Disj atoms conds head =>
      exists s, (forall A, In A atoms -> atom_sat s A) /\ all_P (cond_sat s) conds /\
        hdef head s /\ forall x, lookup y x = hlook head s x
  end.

Definition dsat (s : val) (D : disj) : Prop :=
  (forall A, In A (d_atoms D) -> atom_sat s A) /\ (forall c, In c (d_conds D) -> cond_sat s c).

Lemma disj_den_iff D y :
  disj_den D y <-> exists s, dsat s D /\ hdef (d_head D) s /\ forall x, lookup y x = hlook (d_head D) s x.
Proof.
  destruct D as [a c hd]. simpl. unfold dsat. simpl. split.
  - intros [s [Ha [Hc Hr]]]. exists s. rewrite all_P_iff in Hc. tauto.
  - intros [s [[Ha Hc] Hr]]. exists s. rewrite all_P_iff. tauto.
Qed.

Definition nf_den (N : list disj) (y : row) : Prop := exists D, In D N /\ disj_den D y.

Lemma cond_sat_neg s n pairs :
  cond_sat s (CNeg n pairs) <-> ~ (exists y, nf_den n y /\ pairs_agree s pairs y).
Proof.
  simpl. unfold nf_den. split; intros Hn [y [Hy Ha]]; apply Hn; exists y; split; auto;
    apply any_P_iff; auto.
Qed.

Lemma disj_den_req D y y' : disj_den D y -> req y y' -> disj_den D y'.
Proof.
  rewrite !disj_den_iff. intros [s [Hs [Hd Hl]]] E. exists s. split; [|split]; auto.
  intros x. rewrite <- E. apply Hl.
Qed.

Lemma nf_den_req N y y' : nf_den N y -> req y y' -> nf_den N y'.
Proof. intros [D [HD Hy]] E. exists D. split; auto. eapply disj_den_req; eauto. Qed.

Lemma nf_den_app N1 N2 y : nf_den (N1 ++ N2) y <-> nf_den N1 y \/ nf_den N2 y.
Proof.
  unfold nf_den. split.
  - intros [D [HD Hy]]. apply in_app_iff in HD as [HD|HD]; [left|right]; eauto.
  - intros [[D [HD Hy]]|[D [HD Hy]]]; exists D; rewrite in_app_iff; auto.
Qed.

Lemma nf_den_flat_map {A} (f : A -> list disj) l y :
  nf_den (flat_map f l) y <-> exists a, In a l /\ nf_den (f a) y.
Proof.
  unfold nf_den. split.
  - intros [D [HD Hy]]. apply in_flat_map in HD as [a [Ha HD]]. eauto.
  - intros [a [Ha [D [HD Hy]]]]. exists D. split; auto. apply in_flat_map. eauto.
Qed.

Lemma nf_den_map (f : disj -> disj) l y :
  nf_den (map f l) y <-> exists D, In D l /\ disj_den (f D) y.
Proof.
  unfold nf_den. split.
  - intros [D [HD Hy]]. apply in_map_iff in HD as [D' [<- HD']]. eauto.
  - intros [D [HD Hy]]. exists (f D). split; auto. apply in_map. auto.
Qed.

(** ** Extensionality in the valuation (Rust payloads by free-variable
    preservation) *)

Definition sameval (s s' : val) : Prop := forall v, s v = s' v.

Lemma tval_ext s s' t : sameval s s' -> tval s t = tval s' t.
Proof. intros E. destruct t; simpl; auto. Qed.

Lemma cden_ext s s' c : sameval s s' -> (cden s c <-> cden s' c).
Proof.
  intros E. induction c as [l op r|t lo hi|t lits|bs IH] using constraint_ind'; simpl;
    rewrite ?(tval_ext s s' _ E); try tauto.
  rewrite !any_P_iff. split; intros [b [Hb Hall]]; exists b; split; auto;
    rewrite all_P_iff in *; intros c Hc; pose proof (proj1 (Forall_forall _ _) IH b Hb) as Ib;
    pose proof (proj1 (Forall_forall _ _) Ib c Hc) as Ic; apply Ic; auto.
Qed.

Lemma envf_ext s s' env : sameval s s' -> forall n, envf s env n = envf s' env n.
Proof. intros E n. unfold envf. destruct (assoc env n) as [[v|]|]; auto. Qed.

Lemma rust_ext (f g : string -> option V) e :
  (forall n, f n = g n) ->
  rust_value H e f = rust_value H e g /\ rust_test H e f = rust_test H e g /\
  rust_iter H e f = rust_iter H e g.
Proof. intros E. apply Hfvp. intros x _. apply E. Qed.

Lemma pairs_agree_ext s s' pairs y : sameval s s' -> (pairs_agree s pairs y <-> pairs_agree s' pairs y).
Proof.
  intros E. unfold pairs_agree. split; intros Ha k o Hk; rewrite (Ha k o Hk);
    destruct o; simpl; auto.
Qed.

Lemma cond_sat_ext s s' c : sameval s s' -> (cond_sat s c <-> cond_sat s' c).
Proof.
  intros E. destruct c as [x y|x v|x|k|e env|x e env|x e env|n pairs]; simpl.
  - rewrite !E. tauto.
  - rewrite E. tauto.
  - rewrite E. tauto.
  - apply cden_ext. auto.
  - rewrite (proj1 (proj2 (rust_ext _ _ e (envf_ext s s' env E)))). tauto.
  - rewrite (proj1 (rust_ext _ _ e (envf_ext s s' env E))), E. tauto.
  - rewrite (proj2 (proj2 (rust_ext _ _ e (envf_ext s s' env E)))).
    split; intros [vs [w Hw]]; exists vs, w; rewrite ?E in *; tauto.
  - split; intros Hn [y [Hy Ha]]; apply Hn; exists y; split; auto;
      apply (pairs_agree_ext _ _ _ _ E); auto.
Qed.

Lemma atom_sat_ext s s' A : sameval s s' -> (atom_sat s A <-> atom_sat s' A).
Proof.
  intros E. unfold atom_sat. split; intros [ts [Ets [t [Ht [Ha Hc]]]]]; exists ts; split; auto;
    exists t; split; auto; split; auto; intros p Hp; destruct (Ha p Hp) as [w [Hw Hs]];
    exists w; rewrite ?E in *; auto.
Qed.

Lemma dsat_ext s s' D : sameval s s' -> (dsat s D <-> dsat s' D).
Proof.
  intros E. unfold dsat. split; intros [Ha Hc]; split; intros x Hx.
  - apply (atom_sat_ext s s' x E). auto.
  - apply (cond_sat_ext s s' x E). auto.
  - apply (atom_sat_ext s s' x E). auto.
  - apply (cond_sat_ext s s' x E). auto.
Qed.

Lemma hdef_ext s s' hd : sameval s s' -> (hdef hd s <-> hdef hd s').
Proof. intros E. unfold hdef. split; intros Hd p Hp; rewrite ?E in *; [rewrite <- E|]; auto. Qed.

Lemma hlook_ext s s' hd x : sameval s s' -> hlook hd s x = hlook hd s' x.
Proof. intros E. unfold hlook, obind. destruct (assoc hd x); auto. Qed.

(** ** Substitution of normal-form variables *)

Definition subst_args (f : string -> string) (l : list (nat * string)) : list (nat * string) :=
  map (fun p => (fst p, f (snd p))) l.

Definition subst_atom (f : string -> string) (A : atom) : atom :=
  Atom (a_rel A) (subst_args f (a_args A)) (a_consts A).

Definition subst_src (f : string -> string) (s : src) : src :=
  match s with SVar v => SVar (f v) | SHost => SHost end.

Definition subst_env (f : string -> string) (env : list (string * src)) : list (string * src) :=
  map (fun p => (fst p, subst_src f (snd p))) env.

Definition subst_term (f : string -> string) (t : term V Rust) : term V Rust :=
  match t with TVar x => TVar (f x) | t => t end.

Fixpoint subst_cons (f : string -> string) (c : constraint V Rust) : constraint V Rust :=
  match c with
  | Compare l op r => Compare (subst_term f l) op (subst_term f r)
  | Between t lo hi => Between (subst_term f t) (subst_term f lo) (subst_term f hi)
  | Member t lits => Member (subst_term f t) lits
  | Or bs => Or (map (map (subst_cons f)) bs)
  end.

Definition subst_cond (f : string -> string) (c : cond) : cond :=
  match c with
  | CEq x y => CEq (f x) (f y)
  | CLit x v => CLit (f x) v
  | CDef x => CDef (f x)
  | CCons k => CCons (subst_cons f k)
  | CTest e env => CTest e (subst_env f env)
  | CLet x e env => CLet (f x) e (subst_env f env)
  | CFor x e env => CFor (f x) e (subst_env f env)
  | CNeg n pairs => CNeg n (map (fun p => (fst p, option_map f (snd p))) pairs)
  end.

Definition subst_head (f : string -> string) (hd : list (string * string)) : list (string * string) :=
  map (fun p => (fst p, f (snd p))) hd.

Definition subst_disj (f : string -> string) (D : disj) : disj :=
  Disj (map (subst_atom f) (d_atoms D)) (map (subst_cond f) (d_conds D)) (subst_head f (d_head D)).

Definition comp (s : val) (f : string -> string) : val := fun v => s (f v).

Lemma tval_subst s f t : tval s (subst_term f t) = tval (comp s f) t.
Proof. destruct t; reflexivity. Qed.

Lemma cden_subst s f c : cden s (subst_cons f c) <-> cden (comp s f) c.
Proof.
  induction c as [l op r|t lo hi|t lits|bs IH] using constraint_ind'; simpl;
    rewrite ?tval_subst; try tauto.
  rewrite !any_P_iff. split.
  - intros [b [Hb Hall]]. apply in_map_iff in Hb as [b' [<- Hb']]. exists b'. split; auto.
    rewrite all_P_iff in *. intros c Hc.
    pose proof (proj1 (Forall_forall _ _) (proj1 (Forall_forall _ _) IH b' Hb') c Hc) as Ic.
    apply Ic. apply Hall. apply in_map. auto.
  - intros [b [Hb Hall]]. exists (map (subst_cons f) b). split; [apply in_map; auto|].
    rewrite all_P_iff in *. intros c' Hc'. apply in_map_iff in Hc' as [c [<- Hc]].
    pose proof (proj1 (Forall_forall _ _) (proj1 (Forall_forall _ _) IH b Hb) c Hc) as Ic.
    apply Ic. auto.
Qed.

Lemma envf_subst s f env n : envf s (subst_env f env) n = envf (comp s f) env n.
Proof.
  unfold envf, subst_env. rewrite assoc_map_snd. destruct (assoc env n) as [[v|]|]; reflexivity.
Qed.

Lemma atom_sat_subst s f A : atom_sat s (subst_atom f A) <-> atom_sat (comp s f) A.
Proof.
  unfold atom_sat, subst_atom, subst_args. simpl. split; intros [ts [Ets [t [Ht [Ha Hc]]]]];
    exists ts; split; auto; exists t; split; auto; split; auto.
  - intros p Hp. apply (Ha (fst p, f (snd p))). apply in_map_iff. exists p. auto.
  - intros p Hp. apply in_map_iff in Hp as [q [<- Hq]]. exact (Ha q Hq).
Qed.

Lemma cond_sat_subst s f c : cond_sat s (subst_cond f c) <-> cond_sat (comp s f) c.
Proof.
  destruct c as [x y|x v|x|k|e env|x e env|x e env|n pairs]; simpl; try reflexivity.
  - apply cden_subst.
  - rewrite (proj1 (proj2 (rust_ext _ _ e (envf_subst s f env)))). reflexivity.
  - rewrite (proj1 (rust_ext _ _ e (envf_subst s f env))). reflexivity.
  - rewrite (proj2 (proj2 (rust_ext _ _ e (envf_subst s f env)))). reflexivity.
  - assert (E : forall y, pairs_agree s (map (fun p => (fst p, option_map f (snd p))) pairs) y <->
                     pairs_agree (comp s f) pairs y).
    { intros y. unfold pairs_agree. split.
      - intros Ha k o Hk. rewrite (Ha k (option_map f o)); [destruct o; reflexivity|].
        apply in_map_iff. exists (k, o). auto.
      - intros Ha k o Hk. apply in_map_iff in Hk as [[k' o'] [Eq Hk]]. inversion Eq; subst.
        rewrite (Ha k o' Hk). destruct o'; reflexivity. }
    split; intros Hn [y [Hy Ha]]; apply Hn; exists y; split; auto; apply E; auto.
Qed.

Lemma dsat_subst s f D : dsat s (subst_disj f D) <-> dsat (comp s f) D.
Proof.
  unfold dsat, subst_disj. simpl. split; intros [Ha Hc]; split.
  - intros A HA. apply atom_sat_subst. apply Ha. apply in_map. auto.
  - intros c Hcc. apply cond_sat_subst. apply Hc. apply in_map. auto.
  - intros A HA. apply in_map_iff in HA as [B [<- HB]]. apply atom_sat_subst. auto.
  - intros c Hcc. apply in_map_iff in Hcc as [d [<- Hd]]. apply cond_sat_subst. auto.
Qed.

Lemma hlook_subst s f hd x : hlook (subst_head f hd) s x = hlook hd (comp s f) x.
Proof. unfold hlook, subst_head. rewrite assoc_map_snd. destruct (assoc hd x); reflexivity. Qed.

Lemma hdef_subst s f hd : hdef (subst_head f hd) s <-> hdef hd (comp s f).
Proof.
  unfold hdef, subst_head. split.
  - intros Hd p Hp. apply (Hd (fst p, f (snd p))). apply in_map_iff. eauto.
  - intros Hd p Hp. apply in_map_iff in Hp as [q [<- Hq]]. apply Hd. auto.
Qed.

Lemma disj_den_subst_comp f D y :
  disj_den (subst_disj f D) y <-> exists s, dsat (comp s f) D /\ hdef (d_head D) (comp s f) /\
                                   forall x, lookup y x = hlook (d_head D) (comp s f) x.
Proof.
  rewrite disj_den_iff. unfold subst_disj at 2. simpl. split.
  - intros [s [Hs [Hd Hl]]]. exists s. rewrite <- dsat_subst, <- hdef_subst. split; auto. split; auto.
    intros x. rewrite <- hlook_subst. auto.
  - intros [s [Hs [Hd Hl]]]. exists s. rewrite dsat_subst, hdef_subst. split; auto. split; auto.
    intros x. rewrite hlook_subst. auto.
Qed.

(** Tagging a disjunct does not change its meaning. *)
Lemma disj_den_tag c D y : disj_den (subst_disj (tag c) D) y <-> disj_den D y.
Proof.
  rewrite disj_den_subst_comp, disj_den_iff. split.
  - intros [s [Hs [Hd Hl]]]. exists (comp s (tag c)). auto.
  - intros [s [Hs [Hd Hl]]]. exists (untag c s).
    assert (E : sameval (comp (untag c s) (tag c)) s) by (intros v; apply untag_tag).
    rewrite (dsat_ext _ _ _ E), (hdef_ext _ _ _ E). split; auto. split; auto.
    intros x. rewrite (hlook_ext _ _ _ _ E). auto.
Qed.

(** ** Conjunction of two disjuncts, renamed apart *)

Definition conj2 (D0 D1 : disj) (extra : list cond) (hd : list (string * string)) : disj :=
  Disj (map (subst_atom (tag "0")) (d_atoms D0) ++ map (subst_atom (tag "1")) (d_atoms D1))
       (map (subst_cond (tag "0")) (d_conds D0) ++ map (subst_cond (tag "1")) (d_conds D1) ++ extra)
       hd.

Lemma dsat_conj2 s D0 D1 extra hd :
  dsat s (conj2 D0 D1 extra hd) <->
  dsat (comp s (tag "0")) D0 /\ dsat (comp s (tag "1")) D1 /\ forall c, In c extra -> cond_sat s c.
Proof.
  rewrite <- !dsat_subst. unfold dsat, conj2, subst_disj. simpl. split.
  - intros [Ha Hc]. repeat split; intros x Hx; [apply Ha|apply Hc|apply Ha|apply Hc|apply Hc];
      rewrite ?in_app_iff; auto.
  - intros [[Ha0 Hc0] [[Ha1 Hc1] He]]. split.
    + intros x Hx. apply in_app_iff in Hx as [Hx|Hx]; auto.
    + intros x Hx. apply in_app_iff in Hx as [Hx|Hx]; [auto|].
      apply in_app_iff in Hx as [Hx|Hx]; auto.
Qed.

Lemma d_head_conj2 D0 D1 extra hd : d_head (conj2 D0 D1 extra hd) = hd.
Proof. reflexivity. Qed.

Lemma comp_combine2_0 s0 s1 : sameval (comp (combine2 s0 s1) (tag "0")) s0.
Proof. intros v. reflexivity. Qed.
Lemma comp_combine2_1 s0 s1 : sameval (comp (combine2 s0 s1) (tag "1")) s1.
Proof. intros v. reflexivity. Qed.

(** ** Natural join and semijoin of disjuncts *)

Definition shared_eqs (h0 h1 : list (string * string)) : list cond :=
  flat_map (fun x => match assoc h0 x, assoc h1 x with
                     | Some v, Some w => [CEq v w]
                     | _, _ => []
                     end) (map fst h0).

Definition join_disj (D0 D1 : disj) : disj :=
  let h0 := subst_head (tag "0") (d_head D0) in
  let h1 := subst_head (tag "1") (d_head D1) in
  conj2 D0 D1 (shared_eqs h0 h1) (h0 ++ h1).

Definition defs_of (hd : list (string * string)) : list cond := map (fun p => CDef (snd p)) hd.

Definition semi_disj (D0 D1 : disj) : disj :=
  let h0 := subst_head (tag "0") (d_head D0) in
  let h1 := subst_head (tag "1") (d_head D1) in
  conj2 D0 D1 (shared_eqs h0 h1 ++ defs_of h1) h0.

Lemma shared_eqs_spec s h0 h1 :
  (forall c, In c (shared_eqs h0 h1) -> cond_sat s c) <->
  (forall x v w, assoc h0 x = Some v -> assoc h1 x = Some w -> s v = s w).
Proof.
  unfold shared_eqs. split.
  - intros Hc x v w E0 E1. apply (Hc (CEq v w)). apply in_flat_map. exists x. split.
    + apply assoc_in in E0. apply in_map_iff. exists (x, v). auto.
    + rewrite E0, E1. simpl. auto.
  - intros Hc c Hin. apply in_flat_map in Hin as [x [_ Hx]].
    destruct (assoc h0 x) eqn:E0; [|destruct Hx]. destruct (assoc h1 x) eqn:E1; [|destruct Hx].
    destruct Hx as [<-|[]]. simpl. eauto.
Qed.

Lemma defs_of_spec s hd : (forall c, In c (defs_of hd) -> cond_sat s c) <-> hdef hd s.
Proof.
  unfold defs_of, hdef. split.
  - intros Hc p Hp. apply (Hc (CDef (snd p))). apply in_map_iff. exists p. auto.
  - intros Hd c Hc. apply in_map_iff in Hc as [p [<- Hp]]. simpl. auto.
Qed.

Lemma hdef_app hd1 hd2 s : hdef (hd1 ++ hd2) s <-> hdef hd1 s /\ hdef hd2 s.
Proof.
  unfold hdef. split.
  - intros Hd. split; intros p Hp; apply Hd; rewrite in_app_iff; auto.
  - intros [H1 H2] p Hp. apply in_app_iff in Hp as [Hp|Hp]; auto.
Qed.

Lemma hlook_some hd s x v : hdef hd s -> hlook hd s x = Some v -> exists u, assoc hd x = Some u /\ s u = Some v.
Proof. unfold hlook, obind. intros _. destruct (assoc hd x); [eauto|discriminate]. Qed.

Definition compat (x y : row) : Prop :=
  forall k v w, lookup x k = Some v -> lookup y k = Some w -> v = w.

Lemma compat_req x x' y y' : compat x y -> req x x' -> req y y' -> compat x' y'.
Proof. intros Hc Ex Ey k v w E1 E2. rewrite <- Ex in E1. rewrite <- Ey in E2. eauto. Qed.

Lemma compatible_den_iff (x y : row) :
  compat x y <-> forall k v w, lookup x k = Some v -> lookup y k = Some w -> v = w.
Proof. reflexivity. Qed.

Lemma join_disj_sound D0 D1 x y r :
  disj_den D0 x -> disj_den D1 y -> compat x y -> req r (merge x y) ->
  disj_den (join_disj D0 D1) r.
Proof.
  rewrite !disj_den_iff, compatible_den_iff. intros [s0 [Hs0 [Hd0 Hl0]]] [s1 [Hs1 [Hd1 Hl1]]] Hc Er.
  exists (combine2 s0 s1). unfold join_disj. rewrite dsat_conj2.
  rewrite (dsat_ext _ _ _ (comp_combine2_0 s0 s1)), (dsat_ext _ _ _ (comp_combine2_1 s0 s1)).
  simpl. split; [split; [auto|split; [auto|]]|split].
  - apply shared_eqs_spec. intros k v w E0 E1.
    unfold subst_head in E0, E1. rewrite assoc_map_snd in E0, E1.
    destruct (assoc (d_head D0) k) as [v0|] eqn:A0; [|discriminate].
    destruct (assoc (d_head D1) k) as [v1|] eqn:A1; [|discriminate].
    inversion E0; inversion E1; subst. unfold tag. simpl.
    assert (Hx : lookup x k = s0 v0) by (rewrite Hl0; unfold hlook; rewrite A0; reflexivity).
    assert (Hy : lookup y k = s1 v1) by (rewrite Hl1; unfold hlook; rewrite A1; reflexivity).
    destruct (s0 v0) as [a|] eqn:Ea.
    + destruct (s1 v1) as [b|] eqn:Eb.
      * f_equal. eapply Hc; eauto.
      * exfalso. apply (Hd1 (k, v1)); [apply assoc_in; auto|exact Eb].
    + exfalso. apply (Hd0 (k, v0)); [apply assoc_in; auto|exact Ea].
  - apply hdef_app. rewrite !hdef_subst.
    rewrite (hdef_ext _ _ _ (comp_combine2_0 s0 s1)), (hdef_ext _ _ _ (comp_combine2_1 s0 s1)). auto.
  - intros k. rewrite Er, lookup_merge, Hl0, Hl1. unfold hlook. rewrite assoc_app.
    unfold subst_head. rewrite !assoc_map_snd.
    destruct (assoc (d_head D0) k) as [v0|] eqn:A0; simpl.
    + destruct (s0 v0) eqn:E; auto. exfalso. apply (Hd0 (k, v0)); [apply assoc_in; auto|exact E].
    + destruct (assoc (d_head D1) k); reflexivity.
Qed.

Lemma join_disj_complete D0 D1 r :
  disj_den (join_disj D0 D1) r ->
  exists x y, disj_den D0 x /\ disj_den D1 y /\ compat x y /\ req r (merge x y).
Proof.
  rewrite disj_den_iff. intros [s [Hs [Hd Hl]]]. unfold join_disj in *.
  rewrite d_head_conj2 in Hd, Hl. rewrite dsat_conj2 in Hs. rewrite hdef_app, !hdef_subst in Hd.
  destruct Hs as [Hs0 [Hs1 He]]. destruct Hd as [Hd0 Hd1].
  pose proof (proj1 (shared_eqs_spec s _ _) He) as He2; clear He; rename He2 into He.
  exists (mkrow (d_head D0) (comp s (tag "0"))), (mkrow (d_head D1) (comp s (tag "1"))).
  split; [|split; [|split]].
  - apply disj_den_iff. exists (comp s (tag "0")). split; auto. split; auto. intros x. apply mkrow_lookup.
  - apply disj_den_iff. exists (comp s (tag "1")). split; auto. split; auto. intros x. apply mkrow_lookup.
  - apply compatible_den_iff. intros k v w Ex Ey. rewrite mkrow_lookup in Ex, Ey.
    unfold hlook, obind in Ex, Ey.
    destruct (assoc (d_head D0) k) as [v0|] eqn:A0; [|discriminate].
    destruct (assoc (d_head D1) k) as [v1|] eqn:A1; [|discriminate].
    assert (Eq : s (tag "0" v0) = s (tag "1" v1)).
    { apply (He k); unfold subst_head; rewrite assoc_map_snd; [rewrite A0|rewrite A1]; reflexivity. }
    unfold comp in Ex, Ey. congruence.
  - intros k. rewrite lookup_merge, !mkrow_lookup, Hl. unfold hlook, obind.
    rewrite assoc_app. unfold subst_head. rewrite !assoc_map_snd.
    destruct (assoc (d_head D0) k) as [v0|] eqn:A0; simpl.
    + unfold comp. destruct (s (tag "0" v0)) eqn:E; auto.
      exfalso. apply (Hd0 (k, v0)); [apply assoc_in; auto|exact E].
    + destruct (assoc (d_head D1) k); reflexivity.
Qed.

Lemma semi_disj_sound D0 D1 x y :
  disj_den D0 x -> disj_den D1 y -> compat x y -> disj_den (semi_disj D0 D1) x.
Proof.
  intros H0 H1 Hc.
  pose proof (join_disj_sound D0 D1 x y (merge x y) H0 H1 Hc (req_refl _)) as J.
  rewrite disj_den_iff in J. destruct J as [s [Hs [Hd Hl]]].
  unfold join_disj in Hs, Hd, Hl. rewrite d_head_conj2 in Hd, Hl. rewrite dsat_conj2 in Hs.
  rewrite hdef_app in Hd.
  apply disj_den_iff. exists s. unfold semi_disj. rewrite d_head_conj2, dsat_conj2.
  destruct Hs as [Hs0 [Hs1 He]]. destruct Hd as [Hd0 Hd1].
  split; [split; [auto|split; [auto|]]|split; [auto|]].
  - intros c Hc'. apply in_app_iff in Hc' as [Hc'|Hc']; auto. exact (proj2 (defs_of_spec s _) Hd1 c Hc').
  - intros k. specialize (Hl k). rewrite lookup_merge in Hl. unfold hlook, obind in *.
    rewrite assoc_app in Hl. rewrite disj_den_iff in H0. destruct H0 as [s0 [_ [Hd00 Hl0]]].
    specialize (Hl0 k). unfold hlook, obind in Hl0.
    destruct (assoc (subst_head (tag "0") (d_head D0)) k) as [v|] eqn:A.
    + unfold subst_head in A. rewrite assoc_map_snd in A.
      destruct (assoc (d_head D0) k) as [u|] eqn:A0; [|discriminate].
      destruct (s0 u) eqn:Eu.
      * rewrite Hl0 in Hl. rewrite Hl0. exact Hl.
      * exfalso. apply (Hd00 (k, u)); [apply assoc_in; auto|exact Eu].
    + unfold subst_head in A. rewrite assoc_map_snd in A.
      destruct (assoc (d_head D0) k); [discriminate|exact Hl0].
Qed.

Lemma semi_disj_complete D0 D1 r :
  disj_den (semi_disj D0 D1) r -> disj_den D0 r /\ exists y, disj_den D1 y /\ compat r y.
Proof.
  rewrite disj_den_iff. intros [s [Hs [Hd0 Hl]]]. unfold semi_disj in *.
  rewrite d_head_conj2 in Hd0, Hl. rewrite dsat_conj2 in Hs. rewrite hdef_subst in Hd0.
  destruct Hs as [Hs0 [Hs1 He]].
  assert (He1 : forall c, In c (shared_eqs (subst_head (tag "0") (d_head D0))
                                 (subst_head (tag "1") (d_head D1))) -> cond_sat s c)
    by (intros c Hc; apply He; apply in_app_iff; auto).
  assert (Hd1 : hdef (subst_head (tag "1") (d_head D1)) s)
    by (apply defs_of_spec; intros c Hc; apply He; apply in_app_iff; auto).
  pose proof (proj1 (shared_eqs_spec s _ _) He1) as He2; clear He1; rename He2 into He1. rewrite hdef_subst in Hd1. split.
  - apply disj_den_iff. exists (comp s (tag "0")). split; auto. split; auto.
    intros x. rewrite Hl, hlook_subst. reflexivity.
  - exists (mkrow (d_head D1) (comp s (tag "1"))). split.
    + apply disj_den_iff. exists (comp s (tag "1")). split; auto. split; auto. intros x. apply mkrow_lookup.
    + apply compatible_den_iff. intros k v w Ex Ey. rewrite mkrow_lookup in Ey. rewrite Hl in Ex.
      unfold hlook, obind in Ex, Ey. unfold subst_head in Ex. rewrite assoc_map_snd in Ex.
      destruct (assoc (d_head D0) k) as [v0|] eqn:A0; [|discriminate].
      destruct (assoc (d_head D1) k) as [v1|] eqn:A1; [|discriminate].
      assert (Eq : s (tag "0" v0) = s (tag "1" v1)).
      { apply (He1 k); unfold subst_head; rewrite assoc_map_snd; [rewrite A0|rewrite A1]; reflexivity. }
      simpl in Ex. unfold comp in Ey. congruence.
Qed.

End NF.
