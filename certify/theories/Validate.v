(** * The RA′ validator: [validate q p]

    [validate q p] accepts when the RA′ plan [p] has the declarations,
    captures and head of the CQ_NF program [q], and the normal form of [p]
    and the normal form of the written-order plan [W(q)] ([Written.v]),
    both projected to the head names, are equivalent by mutual containment:

    - each disjunct is normalised by eliminating variable identities
      ([CEq x y]: substitute [x := y]) and dropping trivial ones, then
      folded: an atom is dropped (with the conditions on variables only it
      read) when a checked homomorphism maps the disjunct into the rest
      ([core], [core_from_sound]);
    - a disjunct [Da] is contained in [Db] when a variable map [θ] from [Db]
      to [Da] (found by an unverified backtracking search and then checked)
      maps the heading of [Db] onto the heading of [Da], every atom of [Db]
      into an atom of [Da] (same relation, a subset of its column bindings
      and constants), and every condition of [Db] to a condition entailed by
      [Da] (Chandra–Merlin homomorphism, extended with conditions);
    - a negation [CNeg] is entailed when [Da] has a negation whose matches,
      restricted to the rows of [Da]'s positive context, are equivalent
      (checked recursively, with fuel) to those of the mapped negation;
    - two unions are equivalent when every disjunct of either is contained
      in a disjunct of the other.

    [validate_sound]: if [validate q p = true] then for every database with
    declared widths, every host satisfying free-variable preservation,
    every parameter row and every tuple,
    [RA.answers_den p t <-> CQ.answers_den q t].
    Completeness is not claimed. *)

From Stdlib Require Import List String Bool Ascii PeanoNat.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational NF Symbolic Written.
From MiniLinq Require CQ RA.

Section Eqb.
Context {V Rust : Type} (H : Host V Rust) (reqb : Rust -> Rust -> bool).
Hypothesis Hreqb : forall a b, reqb a b = true -> a = b.

Notation atom := (atom V Rust).
Notation cond := (cond V Rust).
Notation disj := (disj V Rust).

Lemma list_eqb_sound_in {A} (eqb : A -> A -> bool) (l m : list A) :
  (forall x, In x l -> forall y, eqb x y = true -> x = y) -> list_eqb eqb l m = true -> l = m.
Proof.
  revert m. induction l as [|x l IH]; intros [|y m] Hx E; simpl in *; try discriminate; auto.
  apply andb_true_iff in E as [E1 E2]. f_equal; [apply Hx; auto|]. apply IH; auto.
Qed.

Definition pair_eqb {A B} (ea : A -> A -> bool) (eb : B -> B -> bool) (p q : A * B) : bool :=
  ea (fst p) (fst q) && eb (snd p) (snd q).

Lemma pair_eqb_sound {A B} (ea : A -> A -> bool) (eb : B -> B -> bool) :
  (forall a b, ea a b = true -> a = b) -> (forall a b, eb a b = true -> a = b) ->
  forall p q, pair_eqb ea eb p q = true -> p = q.
Proof.
  intros Ha Hb [a b] [c d] E. unfold pair_eqb in E. simpl in E.
  apply andb_true_iff in E as [E1 E2]. f_equal; auto.
Qed.

Definition opt_eqb {A} (eqb : A -> A -> bool) (a b : option A) : bool :=
  match a, b with Some x, Some y => eqb x y | None, None => true | _, _ => false end.

Lemma opt_eqb_sound {A} (eqb : A -> A -> bool) :
  (forall a b, eqb a b = true -> a = b) -> forall a b, opt_eqb eqb a b = true -> a = b.
Proof. intros He [a|] [b|] E; simpl in E; try discriminate; auto. f_equal. auto. Qed.

Lemma str_eqb_sound a b : String.eqb a b = true -> a = b.
Proof. apply String.eqb_eq. Qed.

Lemma v_eqb_sound a b : v_eqb H a b = true -> a = b.
Proof. apply (v_eqb_spec H). Qed.

Definition term_eqb (a b : term V Rust) : bool :=
  match a, b with
  | TVar x, TVar y => String.eqb x y
  | TLit u, TLit v => v_eqb H u v
  | TClosed e, TClosed f => reqb e f
  | _, _ => false
  end.

Lemma term_eqb_sound a b : term_eqb a b = true -> a = b.
Proof.
  destruct a, b; simpl; intros E; try discriminate; f_equal;
    [apply str_eqb_sound|apply v_eqb_sound|apply Hreqb]; auto.
Qed.

Definition cmp_eqb (a b : comparison) : bool :=
  match a, b with
  | Relational.CEq, Relational.CEq | CNe, CNe | CLt, CLt | CLe, CLe | CGt, CGt | CGe, CGe => true
  | _, _ => false
  end.

Lemma cmp_eqb_sound a b : cmp_eqb a b = true -> a = b.
Proof. destruct a, b; simpl; congruence. Qed.

Fixpoint cons_eqb (a b : constraint V Rust) : bool :=
  match a, b with
  | Compare l o r, Compare l' o' r' => term_eqb l l' && cmp_eqb o o' && term_eqb r r'
  | Between t lo hi, Between t' lo' hi' => term_eqb t t' && term_eqb lo lo' && term_eqb hi hi'
  | Member t ls, Member t' ls' => term_eqb t t' && list_eqb (v_eqb H) ls ls'
  | Or bs, Or bs' => list_eqb (list_eqb cons_eqb) bs bs'
  | _, _ => false
  end.

Lemma cons_eqb_sound a : forall b, cons_eqb a b = true -> a = b.
Proof.
  induction a as [l o r|t lo hi|t ls|bs IH] using constraint_ind'; intros [l' o' r'|t' lo' hi'|t' ls'|bs'] E;
    simpl in E; try discriminate; rewrite ?andb_true_iff in E.
  - destruct E as [[E1 E2] E3]. apply term_eqb_sound in E1, E3. apply cmp_eqb_sound in E2. subst. auto.
  - destruct E as [[E1 E2] E3]. apply term_eqb_sound in E1, E2, E3. subst. auto.
  - destruct E as [E1 E2]. apply term_eqb_sound in E1. apply (list_eqb_sound _ v_eqb_sound) in E2. subst. auto.
  - f_equal. apply (list_eqb_sound_in _ _ _ (fun b Hb b' Eb => list_eqb_sound_in _ _ _
                     (fun c Hc c' Ec => proj1 (Forall_forall _ _) (proj1 (Forall_forall _ _) IH b Hb) c Hc c' Ec) Eb) E).
Qed.

Definition src_eqb (a b : src) : bool :=
  match a, b with SVar x, SVar y => String.eqb x y | SHost, SHost => true | _, _ => false end.

Lemma src_eqb_sound a b : src_eqb a b = true -> a = b.
Proof. destruct a, b; simpl; intros E; try discriminate; auto. f_equal. apply str_eqb_sound. auto. Qed.

Definition env_eqb : list (string * src) -> list (string * src) -> bool :=
  list_eqb (pair_eqb String.eqb src_eqb).

Lemma env_eqb_sound a b : env_eqb a b = true -> a = b.
Proof. apply list_eqb_sound. apply pair_eqb_sound; [apply str_eqb_sound|apply src_eqb_sound]. Qed.

Definition arg_eqb : nat * string -> nat * string -> bool := pair_eqb Nat.eqb String.eqb.
Lemma arg_eqb_sound a b : arg_eqb a b = true -> a = b.
Proof. apply pair_eqb_sound; [apply Nat.eqb_eq|apply str_eqb_sound]. Qed.

Definition const_eqb : nat * term V Rust -> nat * term V Rust -> bool := pair_eqb Nat.eqb term_eqb.
Lemma const_eqb_sound a b : const_eqb a b = true -> a = b.
Proof. apply pair_eqb_sound; [apply Nat.eqb_eq|apply term_eqb_sound]. Qed.

(** Syntactic identity of conditions other than negations. *)
Definition cond_eqb (a b : cond) : bool :=
  match a, b with
  | CEq x y, CEq x' y' => String.eqb x x' && String.eqb y y'
  | CLit x v, CLit x' v' => String.eqb x x' && v_eqb H v v'
  | CDef x, CDef x' => String.eqb x x'
  | CCons k, CCons k' => cons_eqb k k'
  | CTest e env, CTest e' env' => reqb e e' && env_eqb env env'
  | CLet x e env, CLet x' e' env' => String.eqb x x' && reqb e e' && env_eqb env env'
  | CFor x e env, CFor x' e' env' => String.eqb x x' && reqb e e' && env_eqb env env'
  | _, _ => false
  end.

Lemma cond_eqb_sound a b : cond_eqb a b = true -> a = b.
Proof.
  destruct a, b; simpl; intros E; try discriminate; rewrite ?andb_true_iff in E;
    repeat match goal with
           | E : _ /\ _ |- _ => destruct E
           | E : String.eqb _ _ = true |- _ => apply str_eqb_sound in E
           | E : v_eqb _ _ _ = true |- _ => apply v_eqb_sound in E
           | E : reqb _ _ = true |- _ => apply Hreqb in E
           | E : env_eqb _ _ = true |- _ => apply env_eqb_sound in E
           | E : cons_eqb _ _ = true |- _ => apply cons_eqb_sound in E
           end; subst; auto.
Qed.

Definition mem_by {A} (eqb : A -> A -> bool) (x : A) (l : list A) : bool := existsb (eqb x) l.

Lemma mem_by_sound {A} (eqb : A -> A -> bool) :
  (forall a b, eqb a b = true -> a = b) -> forall x l, mem_by eqb x l = true -> In x l.
Proof.
  intros He x l E. unfold mem_by in E. apply existsb_exists in E as [y [Hy Ey]].
  apply He in Ey. subst. auto.
Qed.

(** [A] reads a tuple whose bindings include those of [B]. *)
Definition atom_incl (B A : atom) : bool :=
  String.eqb (a_rel B) (a_rel A) &&
  forallb (fun p => mem_by arg_eqb p (a_args A)) (a_args B) &&
  forallb (fun p => mem_by const_eqb p (a_consts A)) (a_consts B).

End Eqb.

Section Validate.
Context {V Rust : Type} (H : Host V Rust) (reqb : Rust -> Rust -> bool).

Notation atom := (atom V Rust).
Notation cond := (cond V Rust).
Notation disj := (disj V Rust).

(** ** Normalisation: eliminate variable identities *)

Definition subst1 (x y : string) : string -> string := fun v => if String.eqb v x then y else v.

Fixpoint find_eq (cs : list cond) : option (string * string) :=
  match cs with
  | [] => None
  | CEq x y :: cs' => if String.eqb x y then find_eq cs' else Some (x, y)
  | _ :: cs' => find_eq cs'
  end.

Fixpoint elim (fuel : nat) (D : disj) : disj :=
  match fuel with
  | O => D
  | S f => match find_eq (d_conds D) with
           | Some (x, y) => elim f (subst_disj (subst1 x y) D)
           | None => D
           end
  end.

Definition trivial (c : cond) : bool :=
  match c with CEq x y => String.eqb x y | _ => false end.

Definition norm (D : disj) : disj :=
  let D' := elim (List.length (d_conds D)) D in
  Disj (d_atoms D') (filter (fun c => negb (trivial c)) (d_conds D')) (d_head D').

(** ** Homomorphisms *)

Definition vmap : Type := list (string * string).
Definition ap (th : vmap) (v : string) : string := match assoc th v with Some w => w | None => v end.

(** Variables that every valuation of [D] defines. *)
Definition anchored (D : disj) (x : string) : bool :=
  existsb (fun A => existsb (fun p => String.eqb (snd p) x) (a_args A)) (d_atoms D) ||
  existsb (fun c => match c with
                    | CDef y | CLet y _ _ | CFor y _ _ | CLit y _ => String.eqb x y
                    | _ => false
                    end) (d_conds D) ||
  existsb (fun p => String.eqb (snd p) x) (d_head D).

Definition lit_by_atom (D : disj) (x : string) (v : V) : bool :=
  existsb (fun A => existsb (fun p => String.eqb (snd p) x &&
                       existsb (fun q => Nat.eqb (fst q) (fst p) &&
                                  match snd q with TLit w => v_eqb H w v | _ => false end) (a_consts A))
                      (a_args A)) (d_atoms D).

Definition pair_vars (pairs : list (string * option string)) : list string :=
  flat_map (fun p => match snd p with Some v => [v] | None => [] end) pairs.

(** The matches of a negation within the context of [Da]: rows of the
    context heading (named by its variables) for which a row of [N] agrees
    on [pairs]. *)
Definition ctx (Da : disj) (vs : list string) : disj :=
  Disj (d_atoms Da) (d_conds Da) (map (fun v => (v, v)) vs).

Definition match_eq (D : disj) (p : string * option string) : option (list cond) :=
  match snd p, assoc (d_head D) (fst p) with
  | Some v, Some w => Some [CEq (tag "0" v) (tag "1" w)]
  | None, None => Some []
  | _, _ => None
  end.

Definition match_eqs (D : disj) (pairs : list (string * option string)) : option (list cond) :=
  l <- mapM (match_eq D) pairs ;; Some (List.concat l).

Definition neg_matches (Da : disj) (vs : list string) (N : list disj) (pairs : list (string * option string))
  : list disj :=
  flat_map (fun D => match match_eqs D pairs with
                     | Some eqs => [conj2 (ctx Da vs) D (eqs ++ defs_of (subst_head (tag "1") (d_head D)))
                                          (map (fun v => (v, tag "0" v)) vs)]
                     | None => []
                     end) N.

(** [eqv false] compares the negated normal forms themselves; [eqv true]
    compares their matches within the context of [Da] (more complete, more
    expensive).  The direct comparison is tried on every negation of [Da]
    before any contextual one. *)
Definition neg_entailed (eqv : bool -> list disj -> list disj -> bool) (Da : disj) (N : list disj)
    (pairs : list (string * option string)) : bool :=
  existsb (fun c => match c with
                    | CNeg Na pa => list_eqb (pair_eqb String.eqb (opt_eqb String.eqb)) pa pairs && eqv false Na N
                    | _ => false
                    end) (d_conds Da) ||
  existsb (fun c => match c with
                    | CNeg Na pa =>
                        let vs := pair_vars pa ++ pair_vars pairs in
                        forallb (anchored Da) vs && eqv true (neg_matches Da vs Na pa) (neg_matches Da vs N pairs)
                    | _ => false
                    end) (d_conds Da).

(** [k'] implies [k]: identical, or every disjunct of [k'] contains the
    conjuncts of some disjunct of [k]. *)
Definition cons_implies (k' k : constraint V Rust) : bool :=
  cons_eqb H reqb k' k ||
  match k', k with
  | Or bs', Or bs =>
      forallb (fun b' => existsb (fun b => forallb (fun x => existsb (fun x' => cons_eqb H reqb x' x) b') b) bs) bs'
  | _, _ => false
  end.

Definition entailed (eqv : bool -> list disj -> list disj -> bool) (Da : disj) (c : cond) : bool :=
  match c with
  | CEq x y => String.eqb x y || mem_by (cond_eqb H reqb) c (d_conds Da)
  | CDef x => anchored Da x
  | CLit x v => mem_by (cond_eqb H reqb) c (d_conds Da) || lit_by_atom Da x v
  | CNeg N pairs => neg_entailed eqv Da N pairs
  | CCons k => existsb (fun c' => match c' with CCons k' => cons_implies k' k | _ => false end) (d_conds Da)
  | _ => mem_by (cond_eqb H reqb) c (d_conds Da)
  end.

Definition head_names (Da Db : disj) : list string := map fst (d_head Da) ++ map fst (d_head Db).

Definition check_hom (eqv : bool -> list disj -> list disj -> bool) (Da Db : disj) (th : vmap) : bool :=
  forallb (fun x => opt_eqb String.eqb (option_map (ap th) (assoc (d_head Db) x)) (assoc (d_head Da) x))
          (head_names Da Db) &&
  forallb (fun p => anchored Da (ap th (snd p))) (d_head Db) &&
  forallb (fun B => existsb (atom_incl H reqb (subst_atom (ap th) B)) (d_atoms Da)) (d_atoms Db) &&
  forallb (fun c => entailed eqv Da (subst_cond (ap th) c)) (d_conds Db).

(** ** Search (not trusted: every result is re-checked by [check_hom]) *)

Definition extend (th : vmap) (vb va : string) : option vmap :=
  match assoc th vb with
  | Some w => if String.eqb w va then Some th else None
  | None => Some ((vb, va) :: th)
  end.

Fixpoint match_args (th : vmap) (bs as_ : list (nat * string)) : option vmap :=
  match bs with
  | [] => Some th
  | (i, vb) :: bs' =>
      match find (fun p => Nat.eqb (fst p) i) as_ with
      | Some (_, va) => match extend th vb va with Some th' => match_args th' bs' as_ | None => None end
      | None => None
      end
  end.

Fixpoint match_env (th : vmap) (eb ea : list (string * src)) : option vmap :=
  match eb, ea with
  | [], [] => Some th
  | (n, SVar vb) :: eb', (n', SVar va) :: ea' =>
      if String.eqb n n' then match extend th vb va with Some th' => match_env th' eb' ea' | None => None end
      else None
  | (n, SHost) :: eb', (n', SHost) :: ea' => if String.eqb n n' then match_env th eb' ea' else None
  | _, _ => None
  end.

Inductive goal : Type := GAtom (A : atom) | GBind (c : cond).

Definition goal_vars (g : goal) : list string :=
  match g with
  | GAtom A => map snd (a_args A)
  | GBind (CLet x _ env) | GBind (CFor x _ env) =>
      x :: flat_map (fun p => match snd p with SVar v => [v] | SHost => [] end) env
  | GBind _ => []
  end.

Definition candidates (Da : disj) (g : goal) : list (vmap -> option vmap) :=
  match g with
  | GAtom B =>
      flat_map (fun A => if String.eqb (a_rel A) (a_rel B) &&
                            forallb (fun p => mem_by (const_eqb H reqb) p (a_consts A)) (a_consts B)
                         then [fun th => match_args th (a_args B) (a_args A)] else []) (d_atoms Da)
  | GBind (CLet x e env) =>
      flat_map (fun c => match c with
                         | CLet x' e' env' =>
                             if reqb e e' then [fun th => match extend th x x' with
                                                          | Some th' => match_env th' env env'
                                                          | None => None end] else []
                         | _ => []
                         end) (d_conds Da)
  | GBind (CFor x e env) =>
      flat_map (fun c => match c with
                         | CFor x' e' env' =>
                             if reqb e e' then [fun th => match extend th x x' with
                                                          | Some th' => match_env th' env env'
                                                          | None => None end] else []
                         | _ => []
                         end) (d_conds Da)
  | GBind _ => []
  end.

Fixpoint dfs (Da : disj) (finish : vmap -> bool) (gs : list goal) (th : vmap) (budget : nat)
  : option vmap * nat :=
  match gs with
  | [] => if finish th then (Some th, budget) else (None, budget)
  | g :: gs' =>
      (fix try (cs : list (vmap -> option vmap)) (budget : nat) : option vmap * nat :=
         match cs with
         | [] => (None, budget)
         | c :: cs' =>
             match budget with
             | O => (None, O)
             | S b =>
                 match c th with
                 | Some th' =>
                     match dfs Da finish gs' th' b with
                     | (Some r, b') => (Some r, b')
                     | (None, b') => try cs' b'
                     end
                 | None => try cs' b
                 end
             end
         end) (candidates Da g) budget
  end.

(** Goal order: prefer goals connected to the variables already mapped. *)
Fixpoint order_goals (fuel : nat) (bound : list string) (gs : list (nat * goal)) : list goal :=
  match fuel with
  | O => map snd gs
  | S f =>
      match gs with
      | [] => []
      | first :: _ =>
          let pick := match find (fun g => existsb (fun v => mem v bound) (goal_vars (snd g))) gs with
                      | Some g => g
                      | None => first
                      end in
          snd pick :: order_goals f (goal_vars (snd pick) ++ bound)
                                  (filter (fun g => negb (Nat.eqb (fst g) (fst pick))) gs)
      end
  end.

Fixpoint number {A} (n : nat) (l : list A) : list (nat * A) :=
  match l with [] => [] | x :: l' => (n, x) :: number (S n) l' end.

Definition goals_of (Db : disj) : list goal :=
  map GAtom (d_atoms Db) ++
  flat_map (fun c => match c with CLet _ _ _ | CFor _ _ _ => [GBind c] | _ => [] end) (d_conds Db).

Definition atom_vars_ (A : atom) : list string := map snd (a_args A).

Definition head_map (Da Db : disj) : vmap :=
  flat_map (fun x => match assoc (d_head Db) x, assoc (d_head Da) x with
                     | Some vb, Some va => [(vb, va)]
                     | _, _ => []
                     end) (map fst (d_head Db)).

Definition search_budget : nat := 20000.

(** [Da] is contained in [Db]: a checked homomorphism from [Db] into [Da],
    searched from the partial map [th0]. *)
(** Variables of [Db] that only occur in definedness conditions are mapped
    to some variable read by an atom of [Da]. *)
Definition complete (Da Db : disj) (th : vmap) : vmap :=
  match flat_map atom_vars_ (d_atoms Da) with
  | w :: _ => th ++ flat_map (fun c => match c with CDef v => [(v, w)] | _ => [] end) (d_conds Db)
  | [] => th
  end.

Definition contained_from (eqv : bool -> list disj -> list disj -> bool) (th0 : vmap) (Da Db : disj) : bool :=
  let gs := goals_of Db in
  match dfs Da (fun th => check_hom eqv Da Db (complete Da Db th))
            (order_goals (List.length gs) (map fst th0) (number 0 gs)) th0 search_budget with
  | (Some _, _) => true
  | (None, _) => false
  end.

Definition contained (eqv : bool -> list disj -> list disj -> bool) (Da Db : disj) : bool :=
  contained_from eqv (head_map Da Db) Da Db.

(** ** Cores: fold redundant atoms before comparing

    An atom of [D] is dropped when a checked homomorphism maps [D] into [D]
    without it.  The search starts from the identity on every variable
    outside the atom's component (variables connected to it through atoms,
    not crossing heading variables): copies made by semijoin reductions are
    folded onto the atoms they copy. *)

Fixpoint drop_at {A} (j : nat) (l : list A) : list A :=
  match l, j with
  | [], _ => []
  | _ :: l', O => l'
  | x :: l', S j' => x :: drop_at j' l'
  end.

Fixpoint grow (fuel : nat) (hd : list string) (atoms : list atom) (comp : list string) : list string :=
  match fuel with
  | O => comp
  | S f =>
      let more := flat_map (fun A => if existsb (fun v => mem v comp) (atom_vars_ A)
                                     then filter (fun v => negb (mem v hd) && negb (mem v comp)) (atom_vars_ A)
                                     else []) atoms in
      match more with
      | [] => comp
      | _ => grow f hd atoms (more ++ comp)
      end
  end.

Definition term_vars (t : term V Rust) : list string := match t with TVar x => [x] | _ => [] end.

Fixpoint cons_vars (k : constraint V Rust) : list string :=
  match k with
  | Compare a _ b => term_vars a ++ term_vars b
  | Between a b c => term_vars a ++ term_vars b ++ term_vars c
  | Member a _ => term_vars a
  | Or ds => flat_map (flat_map cons_vars) ds
  end.

(** Variables a condition reads or binds (only used to choose which
    conditions to drop; the drop itself is checked). *)
Definition cond_vars (c : cond) : list string :=
  let envv := flat_map (fun p => match snd p with SVar v => [v] | SHost => [] end) in
  match c with
  | CEq x y => [x; y]
  | CLit x _ | CDef x => [x]
  | CCons k => cons_vars k
  | CTest _ env => envv env
  | CLet x _ env | CFor x _ env => x :: envv env
  | CNeg _ pairs => pair_vars pairs
  end.

(** [D] without atom [j] and without the conditions on variables that only
    atom [j] read. *)
Definition drop_atom (j : nat) (A : atom) (D : disj) : disj :=
  let rest := drop_at j (d_atoms D) in
  let kept := flat_map atom_vars_ rest ++ map snd (d_head D) ++
              flat_map (fun c => match c with CLet x _ _ | CFor x _ _ => [x] | _ => [] end) (d_conds D) in
  let gone := filter (fun v => negb (mem v kept)) (atom_vars_ A) in
  Disj rest (filter (fun c => negb (existsb (fun v => mem v gone) (cond_vars c))) (d_conds D)) (d_head D).

Definition fold_seed (D : disj) (A : atom) : vmap :=
  let hd := map snd (d_head D) in
  let comp := grow (List.length (d_atoms D)) hd (d_atoms D) (filter (fun v => negb (mem v hd)) (atom_vars_ A)) in
  let vars := flat_map goal_vars (goals_of D) ++ hd in
  map (fun v => (v, v)) (filter (fun v => negb (mem v comp)) vars).

Fixpoint core_from (eqv : bool -> list disj -> list disj -> bool) (fuel j : nat) (D : disj) : disj :=
  match fuel with
  | O => D
  | S f =>
      match nth_error (d_atoms D) j with
      | None => D
      | Some A =>
          let D' := drop_atom j A D in
          if contained_from eqv (fold_seed D A) D' D then core_from eqv f j D' else core_from eqv f (S j) D
      end
  end.

Definition core (eqv : bool -> list disj -> list disj -> bool) (D : disj) : disj :=
  core_from eqv (2 * List.length (d_atoms D) + 1) 0 D.

(** [depth]: how many nested contextual comparisons of negations are
    allowed.  Each contextual comparison runs with one less; at [0] only
    direct comparisons remain.  This bounds the recursion, which otherwise
    nests contexts exponentially on chained fallbacks. *)
Fixpoint nf_equiv (fuel : nat) (depth : nat) (N1 N2 : list disj) {struct fuel} : bool :=
  match fuel with
  | O => false
  | S f =>
      let eqv := fun (ctxt : bool) => if ctxt then match depth with O => fun _ _ => false | S k => nf_equiv f k end
                                     else nf_equiv f depth in
      let M1 := map (fun D => core eqv (norm D)) N1 in
      let M2 := map (fun D => core eqv (norm D)) N2 in
      forallb (fun Da => existsb (fun Db => contained eqv Da Db) M2) M1 &&
      forallb (fun Db => existsb (fun Da => contained eqv Db Da) M1) M2
  end.

Definition nf_fuel : nat := 8.
Definition nf_depth : nat := 2.

Definition capture_eqb (a b : capture V Rust) : bool :=
  match a, b with
  | CapLet x e, CapLet y f => String.eqb x y && reqb e f
  | CapGuard e, CapGuard f => reqb e f
  | _, _ => false
  end.

Definition decl_eqb : decl -> decl -> bool := pair_eqb String.eqb (list_eqb String.eqb).

(** [None]: accepted.  [Some reason]: rejected. *)
Definition validate_reason (q : CQ.program V Rust) (p : RA.plan V Rust) : option string :=
  let head := CQ.head (CQ.query_of q) in
  if negb (list_eqb decl_eqb (RA.p_decls p) (CQ.decls q)) then Some "declarations differ"%string
  else if negb (list_eqb capture_eqb (RA.p_captures p) (CQ.captures (CQ.query_of q))) then
    Some "captures differ"%string
  else if negb (list_eqb String.eqb (RA.p_head p) head) then Some "output head differs"%string
  else
    match written q with
    | None => Some "query outside the written-order translation (W) fragment"%string
    | Some w =>
        match sym_plan H w with
        | None => Some "written plan outside the normal-form fragment"%string
        | Some N1 =>
            match sym_plan H p with
            | None => Some "plan outside the normal-form fragment (unknown name or unbound constraint variable)"%string
            | Some N2 =>
                if nf_equiv nf_fuel nf_depth (map (proj_disj head) N1) (map (proj_disj head) N2) then None
                else Some "normal forms not proved equivalent"%string
            end
        end
    end.

Definition validate (q : CQ.program V Rust) (p : RA.plan V Rust) : bool :=
  match validate_reason q p with None => true | Some _ => false end.

End Validate.

(** ** Soundness *)

Section Sound.
Context {V Rust : Type} (H : Host V Rust) (reqb : Rust -> Rust -> bool).
Hypothesis Hreqb : forall a b, reqb a b = true -> a = b.
Hypothesis Hfvp : FreeVariablePreservation H.
Context (db : database V) (h : row V).

Notation disj := (disj V Rust).
Notation cond := (cond V Rust).
Notation disj_den := (disj_den H db h).
Notation nf_den := (nf_den H db h).
Notation dsat := (dsat H db h).
Notation cond_sat := (cond_sat H db h).
Notation atom_sat := (atom_sat H db h).

Lemma find_eq_in (cs : list cond) x y : find_eq cs = Some (x, y) -> In (CEq x y) cs.
Proof.
  induction cs as [|c cs IH]; simpl; [discriminate|].
  destruct c as [a b|a v|a|k|e env|a e env|a e env|n ps]; intros E; try (right; apply IH; exact E).
  destruct (String.eqb a b); [right; apply IH; exact E|]. inversion E; subst. left. reflexivity.
Qed.

Lemma elim_step (D : disj) x y r : In (CEq x y) (d_conds D) ->
  (disj_den (subst_disj (subst1 x y) D) r <-> disj_den D r).
Proof.
  intros Hin. split.
  - intros Hr. apply (disj_den_subst_comp H db h Hfvp) in Hr as [s [Hs [Hd Hl]]].
    apply disj_den_iff. exists (comp s (subst1 x y)). auto.
  - intros Hr. apply disj_den_iff in Hr as [s [Hs [Hd Hl]]].
    apply (disj_den_subst_comp H db h Hfvp). exists s.
    assert (E : sameval (comp s (subst1 x y)) s).
    { intros v. unfold comp, subst1. destruct (String.eqb v x) eqn:Ev; auto.
      apply String.eqb_eq in Ev. subst. destruct Hs as [_ Hc]. specialize (Hc _ Hin). simpl in Hc. congruence. }
    rewrite (dsat_ext H db h Hfvp _ _ _ E), (hdef_ext _ _ _ E). split; auto. split; auto.
    intros z. rewrite (hlook_ext _ _ _ _ E). auto.
Qed.

Lemma elim_sound f (D : disj) r : disj_den (elim f D) r <-> disj_den D r.
Proof.
  revert D. induction f as [|f IH]; intros D; simpl; [tauto|].
  destruct (find_eq (d_conds D)) as [[x y]|] eqn:E; [|tauto].
  rewrite IH. apply elim_step. apply find_eq_in. auto.
Qed.

Lemma norm_sound (D : disj) r : disj_den (norm D) r <-> disj_den D r.
Proof.
  rewrite <- (elim_sound (List.length (d_conds D)) D r). unfold norm.
  destruct (elim (List.length (d_conds D)) D) as [a c hd]. rewrite !disj_den_iff.
  unfold dsat. simpl. split; intros [s [[Ha Hc] [Hd Hl]]]; exists s; (split; [split|split]); auto.
  - intros c0 Hin. destruct (trivial c0) eqn:Et.
    + destruct c0; simpl in Et; try discriminate. apply String.eqb_eq in Et. subst. simpl. reflexivity.
    + apply Hc. apply filter_In. rewrite Et. auto.
  - intros c0 Hin. apply filter_In in Hin as [Hin _]. auto.
Qed.

Lemma atom_incl_sound B A s : atom_incl H reqb B A = true -> atom_sat s A -> atom_sat s B.
Proof.
  unfold atom_incl. rewrite !andb_true_iff, !forallb_forall. intros [[Er Hargs] Hcs] [ts [Ets [t [Ht [Ha Hc]]]]].
  apply String.eqb_eq in Er. exists ts. rewrite Er. split; auto. exists t. split; auto. split.
  - intros p Hp. apply Ha. apply (mem_by_sound _ arg_eqb_sound). apply Hargs. auto.
  - intros p Hp. apply Hc. apply (mem_by_sound _ (const_eqb_sound H reqb Hreqb)). apply Hcs. auto.
Qed.

Lemma anchored_def (Da : disj) s x : anchored Da x = true -> dsat s Da -> hdef (d_head Da) s -> s x <> None.
Proof.
  unfold anchored. intros E [Ha Hcs] Hd. apply orb_true_iff in E as [E|E]; [apply orb_true_iff in E as [E|E]|].
  - apply existsb_exists in E as [A [HA Hp]]. apply existsb_exists in Hp as [q [Hq Eq]].
    apply String.eqb_eq in Eq. subst.
    destruct (Ha A HA) as [ts [_ [t [_ [Hargs _]]]]]. destruct (Hargs q Hq) as [w [_ Ew]]. congruence.
  - apply existsb_exists in E as [c [Hc Ec]]. specialize (Hcs c Hc).
    destruct c; simpl in Ec; try discriminate; apply String.eqb_eq in Ec; subst; simpl in Hcs.
    + congruence.
    + exact Hcs.
    + destruct Hcs as [w [_ Ew]]. congruence.
    + destruct Hcs as [vs [w [_ [_ Ew]]]]. congruence.
  - apply existsb_exists in E as [p [Hp Ep]]. apply String.eqb_eq in Ep. subst. apply Hd. auto.
Qed.

Lemma lit_by_atom_sound (Da : disj) s x v : lit_by_atom H Da x v = true -> dsat s Da -> s x = Some v.
Proof.
  unfold lit_by_atom. intros E [Ha _].
  apply existsb_exists in E as [A [HA E]]. apply existsb_exists in E as [p [Hp E]].
  apply andb_true_iff in E as [Ex E]. apply String.eqb_eq in Ex. subst x.
  apply existsb_exists in E as [q [Hq E]]. apply andb_true_iff in E as [Ei E].
  apply Nat.eqb_eq in Ei. destruct (snd q) as [|w|] eqn:Eq; simpl in E; try discriminate.
  apply (v_eqb_spec H) in E. subst w.
  destruct (Ha A HA) as [ts [_ [t [_ [Hargs Hc]]]]].
  destruct (Hargs p Hp) as [w1 [E1 S1]]. destruct (Hc q Hq) as [w2 [E2 N2]].
  rewrite Eq in E2. simpl in E2. inversion E2; subst. rewrite Ei in N2. congruence.
Qed.

Lemma assoc_map_pair (f : string -> string) vs x :
  assoc (map (fun v => (v, f v)) vs) x = if mem x vs then Some (f x) else None.
Proof.
  induction vs as [|v vs IH]; simpl; auto. unfold mem. simpl.
  destruct (String.eqb x v) eqn:E; simpl; [|exact IH]. apply String.eqb_eq in E. subst. reflexivity.
Qed.

Lemma Forall2_in_l {A B} (R : A -> B -> Prop) l l' a :
  Forall2 R l l' -> In a l -> exists b, In b l' /\ R a b.
Proof.
  induction 1 as [|x y l l' Hxy Hl IH]; simpl; [tauto|].
  intros [<-|Ha]; [eauto|]. destruct (IH Ha) as [b [Hb Rb]]. eauto.
Qed.

Lemma match_eqs_facts (D : disj) pairs eqs : match_eqs D pairs = Some eqs ->
  (forall k o, In (k, o) pairs ->
     match o, assoc (d_head D) k with
     | Some v, Some w => In (CEq (tag "0" v) (tag "1" w)) eqs
     | None, None => True
     | _, _ => False
     end) /\
  (forall c, In c eqs -> exists k v w, In (k, Some v) pairs /\ assoc (d_head D) k = Some w /\
                                   c = CEq (tag "0" v) (tag "1" w)).
Proof.
  unfold match_eqs. intros E. apply bind_some in E as [l [El E]]. injection E as E. subst eqs.
  pose proof (mapM_Forall2 _ _ _ El) as F. split.
  - intros k o Hin. destruct (Forall2_in_l _ _ _ _ F Hin) as [b [Hb Eb]]. unfold match_eq in Eb. simpl in Eb.
    destruct o as [v|], (assoc (d_head D) k) as [w|]; inversion Eb; subst; auto.
    apply in_concat. exists [CEq (tag "0" v) (tag "1" w)]. split; [auto|left; auto].
  - intros c Hc. apply in_concat in Hc as [b [Hb Hc]].
    destruct (Forall2_in_r _ _ _ _ F Hb) as [[k o] [Hp Ep]]. unfold match_eq in Ep. simpl in Ep.
    destruct o as [v|], (assoc (d_head D) k) as [w|] eqn:A; inversion Ep; subst; try (destruct Hc; fail).
    destruct Hc as [<-|[]]. exists k, v, w. repeat split; auto.
Qed.

Lemma match_eqs_some (D : disj) pairs :
  (forall p, In p pairs -> match_eq D p <> None) -> exists eqs, match_eqs D pairs = Some eqs.
Proof.
  intros Hp. destruct (mapM_some_each (match_eq D) pairs) as [l El].
  - intros p Hin. destruct (match_eq D p) eqn:E; [eauto|exfalso; apply (Hp p Hin E)].
  - exists (List.concat l). unfold match_eqs. rewrite El. reflexivity.
Qed.

Lemma neg_matches_spec (Da : disj) vs N pairs s :
  dsat s Da -> (forall v, In v vs -> s v <> None) -> (forall v, In v (pair_vars pairs) -> In v vs) ->
  ((exists y, nf_den N y /\ pairs_agree s pairs y) <->
   nf_den (neg_matches Da vs N pairs) (mkrow (map (fun v => (v, v)) vs) s)).
Proof.
  intros Hs Hdef Hvs.
  assert (Aid : forall x, assoc (map (fun v => (v, v)) vs) x = if mem x vs then Some x else None)
    by (intros x; exact (assoc_map_pair (fun v => v) vs x)).
  assert (Hrho : forall x, lookup (mkrow (map (fun v => (v, v)) vs) s) x = if mem x vs then s x else None).
  { intros x. rewrite mkrow_lookup. unfold hlook. rewrite Aid. destruct (mem x vs); reflexivity. }
  assert (Hctx : forall t, sameval t s -> dsat t (ctx Da vs)).
  { intros t E. eapply (proj2 (dsat_ext H db h Hfvp _ _ _ E)). exact Hs. }
  split.
  - intros [y [[D [HD Hy]] Hag]].
    pose proof Hy as Hy'. apply disj_den_iff in Hy' as [sD [HsD [HdD HlD]]].
    destruct (match_eqs_some D pairs) as [eqs Eeqs].
    { intros [k o] Hin. unfold match_eq. simpl. specialize (Hag k o Hin). rewrite HlD in Hag.
      unfold hlook, obind in Hag. destruct o as [v|], (assoc (d_head D) k) as [w|] eqn:A; try discriminate.
      - exfalso. apply (Hdef v); [apply Hvs; unfold pair_vars; apply in_flat_map; exists (k, Some v); simpl; auto|].
        congruence.
      - exfalso. apply (HdD (k, w)); [apply assoc_in; auto|auto]. }
    destruct (match_eqs_facts D pairs eqs Eeqs) as [_ Feq].
    eexists. split.
    + unfold neg_matches. apply in_flat_map. exists D. split; auto. rewrite Eeqs. left. reflexivity.
    + apply disj_den_iff. exists (combine2 s sD). rewrite d_head_conj2.
      split; [|split].
      * eapply (proj2 (dsat_conj2 H db h Hfvp _ _ _ _ _)). split; [apply Hctx; apply comp_combine2_0|].
        split; [eapply (proj2 (dsat_ext H db h Hfvp _ _ _ (comp_combine2_1 s sD))); exact HsD|].
        intros c Hc. apply in_app_iff in Hc as [Hc|Hc].
        -- destruct (Feq c Hc) as [k [v [w [Hk [A ->]]]]]. simpl.
           specialize (Hag k (Some v) Hk). rewrite HlD in Hag. unfold hlook in Hag. rewrite A in Hag.
           simpl in Hag. simpl. congruence.
        -- eapply (proj2 (defs_of_spec H db h _ _)). eapply (proj2 (hdef_subst _ _ _)).
           eapply (proj2 (hdef_ext _ _ _ (comp_combine2_1 s sD))). exact HdD. exact Hc.
      * intros p Hp. apply in_map_iff in Hp as [v [<- Hv]]. simpl. apply Hdef. auto.
      * intros x. rewrite Hrho. unfold hlook. rewrite (assoc_map_pair (tag "0")).
        destruct (mem x vs); reflexivity.
  - intros [M [HM Hm]]. unfold neg_matches in HM. apply in_flat_map in HM as [D [HD HM]].
    destruct (match_eqs D pairs) as [eqs|] eqn:Eeqs; [|destruct HM].
    destruct HM as [<-|[]]. destruct (match_eqs_facts D pairs eqs Eeqs) as [Fp _].
    apply disj_den_iff in Hm as [t [Ht [Hdt Hlt]]]. rewrite d_head_conj2 in Hdt, Hlt.
    eapply (proj1 (dsat_conj2 H db h Hfvp _ _ _ _ _)) in Ht as [Ht0 [Ht1 He]].
    assert (Hd1 : hdef (d_head D) (comp t (tag "1"))).
    { eapply (proj1 (hdef_subst _ _ _)). eapply (proj1 (defs_of_spec H db h _ _)). intros c Hc. apply He.
      apply in_app_iff. auto. }
    exists (mkrow (d_head D) (comp t (tag "1"))). split.
    + exists D. split; auto. apply disj_den_iff. exists (comp t (tag "1")). split; auto. split; auto.
      intros x. apply mkrow_lookup.
    + intros k o Hin. specialize (Fp k o Hin). rewrite mkrow_lookup. unfold hlook.
      destruct o as [v|], (assoc (d_head D) k) as [w|] eqn:A; try contradiction; simpl; auto.
      assert (Ev : mem v vs = true)
        by (apply mem_In; apply Hvs; unfold pair_vars; apply in_flat_map; exists (k, Some v); simpl; auto).
      specialize (He _ (proj2 (in_app_iff _ _ _) (or_introl Fp))). simpl in He.
      specialize (Hlt v). rewrite Hrho, Ev in Hlt. unfold hlook in Hlt.
      rewrite (assoc_map_pair (tag "0")), Ev in Hlt. simpl in Hlt. unfold comp. congruence.
Qed.

Lemma cons_implies_sound k' k s : cons_implies H reqb k' k = true -> cden H h s k' -> cden H h s k.
Proof.
  unfold cons_implies. intros E Hk. apply orb_true_iff in E as [E|E].
  - apply (cons_eqb_sound H reqb Hreqb) in E. subst. exact Hk.
  - destruct k' as [| | |bs'], k as [| | |bs]; try discriminate. simpl in Hk |- *.
    rewrite forallb_forall in E. apply any_P_iff in Hk as [b' [Hb' Hall]]. apply any_P_iff.
    destruct (proj1 (existsb_exists _ _) (E b' Hb')) as [b [Hb Hsub]]. exists b. split; auto.
    apply all_P_iff. rewrite all_P_iff in Hall. rewrite forallb_forall in Hsub. intros x Hx.
    destruct (proj1 (existsb_exists _ _) (Hsub x Hx)) as [x' [Hx' Ex]].
    apply (cons_eqb_sound H reqb Hreqb) in Ex. subst. auto.
Qed.

Lemma entailed_sound eqv (Heqv : forall b N1 N2, eqv b N1 N2 = true -> forall y, nf_den N1 y <-> nf_den N2 y)
    (Da : disj) c s :
  entailed H reqb eqv Da c = true -> dsat s Da -> hdef (d_head Da) s -> cond_sat s c.
Proof.
  intros E Hs Hd.
  assert (Mem : mem_by (cond_eqb H reqb) c (d_conds Da) = true -> cond_sat s c).
  { intros M. apply (mem_by_sound _ (cond_eqb_sound H reqb Hreqb)) in M. destruct Hs as [_ Hc]. auto. }
  destruct c as [x y|x v|x|k|e env|x e env|x e env|N pairs]; simpl in E; try (apply Mem; exact E).
  - apply orb_true_iff in E as [E|E]; [apply String.eqb_eq in E; subst; reflexivity|apply Mem; exact E].
  - apply orb_true_iff in E as [E|E]; [apply Mem; exact E|]. exact (lit_by_atom_sound Da s x v E Hs).
  - exact (anchored_def Da s x E Hs Hd).
  - apply existsb_exists in E as [c' [Hc' E]]. destruct c' as [| | |k'| | | |]; simpl in E; try discriminate.
    destruct Hs as [_ Hcs]. specialize (Hcs _ Hc'). simpl in Hcs. exact (cons_implies_sound k' k s E Hcs).
  - unfold neg_entailed in E. apply orb_true_iff in E as [E|E];
      apply existsb_exists in E as [c [Hc E]];
      destruct c as [| | | | | | |Na pa]; simpl in E; try discriminate;
      assert (Sa0 : cond_sat s (CNeg Na pa)) by (destruct Hs as [_ Hcs]; auto).
    { apply andb_true_iff in E as [Ep En].
      apply (list_eqb_sound _ (pair_eqb_sound _ _ str_eqb_sound (opt_eqb_sound _ str_eqb_sound))) in Ep. subst pa.
      eapply (proj2 (cond_sat_neg H db h _ _ _)). intros [y [Hy Hag]].
      eapply (proj1 (cond_sat_neg H db h _ _ _) Sa0). exists y. split; auto.
      eapply (proj2 (Heqv _ _ _ En y)). exact Hy. }
    apply andb_true_iff in E as [Ha Eq].
    rewrite forallb_forall in Ha.
    set (vs := pair_vars pa ++ pair_vars pairs) in *.
    assert (Hdef : forall v, In v vs -> s v <> None) by (intros v Hv; apply (anchored_def Da); auto).
    assert (Sa : cond_sat s (CNeg Na pa)) by (destruct Hs as [_ Hcs]; auto).
    assert (Vb : forall v, In v (pair_vars pairs) -> In v vs) by (intros v Hv; unfold vs; apply in_app_iff; auto).
    assert (Va : forall v, In v (pair_vars pa) -> In v vs) by (intros v Hv; unfold vs; apply in_app_iff; auto).
    eapply (proj2 (cond_sat_neg H db h _ _ _)). intros Hex.
    eapply (proj1 (neg_matches_spec Da vs N pairs s Hs Hdef Vb)) in Hex.
    eapply (proj2 (Heqv _ _ _ Eq _)) in Hex.
    eapply (proj2 (neg_matches_spec Da vs Na pa s Hs Hdef Va)) in Hex.
    eapply (proj1 (cond_sat_neg H db h _ _ _) Sa). exact Hex.
Qed.

Lemma check_hom_sound eqv (Heqv : forall b N1 N2, eqv b N1 N2 = true -> forall y, nf_den N1 y <-> nf_den N2 y)
    (Da Db : disj) th r :
  check_hom H reqb eqv Da Db th = true -> disj_den Da r -> disj_den Db r.
Proof.
  unfold check_hom. rewrite !andb_true_iff, !forallb_forall. intros [[[Hh Hanc] Hat] Hc] HDa.
  apply disj_den_iff in HDa as [s [Hs [Hd Hl]]]. apply disj_den_iff. exists (comp s (ap th)).
  split; [split|split].
  - intros B HB. destruct (proj1 (existsb_exists _ _) (Hat B HB)) as [A [HA Hi]].
    eapply (proj1 (atom_sat_subst H db h _ _ _)). apply (atom_incl_sound _ A); auto. destruct Hs as [Ha _]. auto.
  - intros c Hc'. eapply (proj1 (cond_sat_subst H db h Hfvp _ _ _)). apply (entailed_sound eqv Heqv Da); auto.
  - intros p Hp. exact (anchored_def Da s _ (Hanc p Hp) Hs Hd).
  - intros x. rewrite Hl. unfold hlook.
    assert (E : option_map (ap th) (assoc (d_head Db) x) = assoc (d_head Da) x).
    { destruct (in_dec string_dec x (head_names Da Db)) as [Hx|Hx].
      - apply (opt_eqb_sound _ str_eqb_sound). apply Hh. auto.
      - unfold head_names in Hx. rewrite in_app_iff in Hx.
        destruct (assoc (d_head Db) x) as [b|] eqn:Eb.
        { exfalso. apply Hx. right. apply assoc_in in Eb. apply in_map_iff. exists (x, b). auto. }
        destruct (assoc (d_head Da) x) as [a|] eqn:Ea.
        { exfalso. apply Hx. left. apply assoc_in in Ea. apply in_map_iff. exists (x, a). auto. }
        reflexivity. }
    rewrite <- E. destruct (assoc (d_head Db) x); reflexivity.
Qed.

Lemma dfs_sound (Da : disj) finish gs th b r b' : dfs H reqb Da finish gs th b = (Some r, b') -> finish r = true.
Proof.
  revert th b. induction gs as [|g gs IH]; intros th b E; simpl in E.
  - destruct (finish th) eqn:F; inversion E; subst; auto.
  - revert b E. generalize (candidates H reqb Da g) as cs.
    induction cs as [|c cs IHc]; intros b E; simpl in E; [discriminate|].
    destruct b as [|b0]; [discriminate|].
    destruct (c th) as [th'|]; [|apply (IHc b0); exact E].
    destruct (dfs H reqb Da finish gs th' b0) as [[r'|] b''] eqn:Ed; simpl in E.
    + inversion E; subst. eapply IH; eauto.
    + apply (IHc b''); exact E.
Qed.

Lemma contained_from_sound eqv (Heqv : forall b N1 N2, eqv b N1 N2 = true -> forall y, nf_den N1 y <-> nf_den N2 y)
    th0 (Da Db : disj) r :
  contained_from H reqb eqv th0 Da Db = true -> disj_den Da r -> disj_den Db r.
Proof.
  intros E. unfold contained_from in E. cbv zeta in E.
  match type of E with
  | context [dfs ?a ?b ?c ?d ?e ?f ?g] => destruct (dfs a b c d e f g) as [[th|] bb] eqn:Ed; [|discriminate]
  end.
  apply dfs_sound in Ed. exact (check_hom_sound eqv Heqv Da Db _ r Ed).
Qed.

Lemma contained_sound eqv (Heqv : forall b N1 N2, eqv b N1 N2 = true -> forall y, nf_den N1 y <-> nf_den N2 y)
    (Da Db : disj) r :
  contained H reqb eqv Da Db = true -> disj_den Da r -> disj_den Db r.
Proof. apply contained_from_sound. exact Heqv. Qed.

Lemma drop_at_in {A} j (l : list A) x : In x (drop_at j l) -> In x l.
Proof.
  revert j. induction l as [|a l IH]; intros [|j]; simpl; try tauto.
  intros [<-|Hx]; [left; auto|right; exact (IH j Hx)].
Qed.

Lemma drop_weaken j A (D : disj) r : disj_den D r -> disj_den (drop_atom j A D) r.
Proof.
  unfold drop_atom. rewrite !disj_den_iff. intros [s [[Ha Hc] [Hd Hl]]].
  exists s. split; [split|split]; simpl; auto.
  - intros B HB. apply Ha. eapply drop_at_in. exact HB.
  - intros c Hc'. apply filter_In in Hc' as [Hc' _]. auto.
Qed.

Lemma core_from_sound eqv (Heqv : forall b N1 N2, eqv b N1 N2 = true -> forall y, nf_den N1 y <-> nf_den N2 y)
    f : forall j (D : disj) r, disj_den (core_from H reqb eqv f j D) r <-> disj_den D r.
Proof.
  induction f as [|f IH]; intros j D r; simpl; [tauto|].
  destruct (nth_error (d_atoms D) j) as [A|]; [|tauto].
  destruct (contained_from H reqb eqv _ _ D) eqn:Ec.
  - rewrite IH. split.
    + intros Hr. exact (contained_from_sound eqv Heqv _ _ D r Ec Hr).
    + apply drop_weaken.
  - apply IH.
Qed.

Lemma prep_sound eqv (Heqv : forall b N1 N2, eqv b N1 N2 = true -> forall y, nf_den N1 y <-> nf_den N2 y)
    (D : disj) r : disj_den (core H reqb eqv (norm D)) r <-> disj_den D r.
Proof. unfold core. rewrite core_from_sound by exact Heqv. apply norm_sound. Qed.

Lemma nf_den_norm (N : list disj) y : nf_den (map norm N) y <-> nf_den N y.
Proof.
  unfold NF.nf_den. split.
  - intros [D [HD Hy]]. apply in_map_iff in HD as [D0 [<- HD0]]. exists D0. split; auto. apply norm_sound. auto.
  - intros [D [HD Hy]]. exists (norm D). split; [apply in_map; auto|]. apply norm_sound. auto.
Qed.

Theorem nf_equiv_sound f : forall b N1 N2, nf_equiv H reqb f b N1 N2 = true -> forall y, nf_den N1 y <-> nf_den N2 y.
Proof.
  induction f as [|f IH]; intros b N1 N2 E y; simpl in E; [discriminate|].
  assert (HE : forall (c : bool) N1 N2,
             (if c then match b with O => fun _ _ => false | S k => nf_equiv H reqb f k end
              else nf_equiv H reqb f b) N1 N2 = true ->
             forall y, nf_den N1 y <-> nf_den N2 y).
  { intros [|] M1 M2 Em; [destruct b as [|k]; [discriminate|exact (IH k M1 M2 Em)]|exact (IH b M1 M2 Em)]. }
  apply andb_true_iff in E as [E1 E2]. rewrite forallb_forall in E1, E2. split.
  - intros [D0 [HD0 Hy]].
    pose proof (E1 _ (in_map _ _ _ HD0)) as HDa.
    apply existsb_exists in HDa as [Db [HDb Hc]]. apply in_map_iff in HDb as [D1 [<- HD1]].
    exists D1. split; auto. apply (proj1 (prep_sound _ HE D1 y)).
    exact (contained_sound _ HE _ _ y Hc (proj2 (prep_sound _ HE D0 y) Hy)).
  - intros [D0 [HD0 Hy]].
    pose proof (E2 _ (in_map _ _ _ HD0)) as HDb.
    apply existsb_exists in HDb as [Da [HDa Hc]]. apply in_map_iff in HDa as [D1 [<- HD1]].
    exists D1. split; auto. apply (proj1 (prep_sound _ HE D1 y)).
    exact (contained_sound _ HE _ _ y Hc (proj2 (prep_sound _ HE D0 y) Hy)).
Qed.

End Sound.

Lemma output_agree {V} (h : row V) head (r s : row V) :
  (forall z, In z head -> lookup r z = lookup s z) -> output h head r = output h head s.
Proof.
  intros E. unfold output. induction head as [|x head IH]; simpl; auto.
  rewrite E by (left; auto). rewrite IH; auto. intros z Hz. apply E. right. auto.
Qed.

Section Main.
Context {V Rust : Type} (H : Host V Rust) (reqb : Rust -> Rust -> bool).
Hypothesis Hreqb : forall a b, reqb a b = true -> a = b.
Hypothesis Hfvp : FreeVariablePreservation H.

Lemma capture_eqb_sound (a b : capture V Rust) : capture_eqb reqb a b = true -> a = b.
Proof.
  destruct a, b; simpl; intros E; try discriminate; rewrite ?andb_true_iff in E.
  - destruct E as [E1 E2]. apply String.eqb_eq in E1. apply Hreqb in E2. subst. auto.
  - apply Hreqb in E. subst. auto.
Qed.

Lemma decl_eqb_sound a b : decl_eqb a b = true -> a = b.
Proof. apply pair_eqb_sound; [apply str_eqb_sound|apply list_eqb_sound; apply str_eqb_sound]. Qed.

(** Same answers for two plans with the same captures and head whose output
    normal forms agree on the head names. *)
Lemma answers_by_nf (p w : RA.plan V Rust) N1 N2 :
  RA.p_captures p = RA.p_captures w -> RA.p_head p = RA.p_head w ->
  sym_plan H w = Some N1 -> sym_plan H p = Some N2 ->
  nf_equiv H reqb nf_fuel nf_depth (map (proj_disj (RA.p_head w)) N1) (map (proj_disj (RA.p_head w)) N2) = true ->
  forall db params t, RA.answers_den H db p params t <-> RA.answers_den H db w params t.
Proof.
  intros Ec Eh E1 E2 Eq db params t. unfold RA.answers_den. rewrite Ec, Eh.
  set (hd := RA.p_head w) in *.
  assert (Key : forall h0 (A B : row V -> Prop) NA NB,
            rep H db h0 A NA -> rep H db h0 B NB ->
            (forall y, nf_den H db h0 (map (proj_disj hd) NA) y -> nf_den H db h0 (map (proj_disj hd) NB) y) ->
            forall rho, A rho -> exists rho', B rho' /\ output h0 hd rho' = output h0 hd rho).
  { intros h0 A B NA NB [SA _] [_ CB] Hm rho Hrho.
    destruct (SA rho Hrho) as [D [HD Dr]].
    assert (Hp : nf_den H db h0 (map (proj_disj hd) NA) (restrict rho hd)).
    { exists (proj_disj hd D). split; [apply in_map; auto|]. apply (proj_disj_iff H db h0).
      exists rho. split; auto. apply req_refl. }
    apply Hm in Hp as [D' [HD' Hr]]. apply in_map_iff in HD' as [D0 [<- HD0]].
    apply (proj_disj_iff H db h0) in Hr as [x [Hx Ex]].
    destruct (CB x (ex_intro _ D0 (conj HD0 Hx))) as [x' [Hx' Ex']].
    exists x'. split; auto. rewrite <- (output_req h0 hd x x' Ex').
    apply output_agree. intros z Hz. specialize (Ex z). rewrite !lookup_restrict in Ex.
    apply mem_In in Hz. rewrite Hz in Ex. auto. }
  split; intros [h0 [Ecap [rho [Hrho Ho]]]]; exists h0; split; auto.
  - destruct (Key h0 _ _ N2 N1 (sym_plan_sound H db h0 Hfvp p N2 E2) (sym_plan_sound H db h0 Hfvp w N1 E1)
                (fun y Hy => proj2 (nf_equiv_sound H reqb Hreqb Hfvp db h0 _ _ _ _ Eq y) Hy) rho Hrho)
      as [rho' [Hr' Eo]]. exists rho'. split; auto. congruence.
  - destruct (Key h0 _ _ N1 N2 (sym_plan_sound H db h0 Hfvp w N1 E1) (sym_plan_sound H db h0 Hfvp p N2 E2)
                (fun y Hy => proj1 (nf_equiv_sound H reqb Hreqb Hfvp db h0 _ _ _ _ Eq y) Hy) rho Hrho)
      as [rho' [Hr' Eo]]. exists rho'. split; auto. congruence.
Qed.

(** The validator is sound: an accepted RA′ plan has the answers of the
    CQ_NF program on every database with declared widths, for every host
    satisfying free-variable preservation. *)
Theorem validate_sound (q : CQ.program V Rust) (p : RA.plan V Rust) :
  validate H reqb q p = true ->
  forall db, db_wf (CQ.decls q) db = true ->
  forall params t, RA.answers_den H db p params t <-> CQ.answers_den H db q params t.
Proof.
  unfold validate. intros E db Hwf params t.
  destruct (validate_reason H reqb q p) as [r|] eqn:Er; [discriminate|]. clear E.
  unfold validate_reason in Er.
  destruct (list_eqb decl_eqb (RA.p_decls p) (CQ.decls q)) eqn:Ed; cbn -[nf_equiv written sym_plan] in Er; [|discriminate].
  destruct (list_eqb (capture_eqb reqb) (RA.p_captures p) (CQ.captures (CQ.query_of q))) eqn:Ec;
    cbn -[nf_equiv written sym_plan] in Er; [|discriminate].
  destruct (list_eqb String.eqb (RA.p_head p) (CQ.head (CQ.query_of q))) eqn:Eh; cbn -[nf_equiv written sym_plan] in Er; [|discriminate].
  destruct (written q) as [w|] eqn:Ew; [|discriminate].
  destruct (sym_plan H w) as [N1|] eqn:E1; [|discriminate].
  destruct (sym_plan H p) as [N2|] eqn:E2; [|discriminate].
  destruct (nf_equiv H reqb nf_fuel nf_depth (map (proj_disj (CQ.head (CQ.query_of q))) N1)
            (map (proj_disj (CQ.head (CQ.query_of q))) N2)) eqn:Eq; [|discriminate].
  apply (list_eqb_sound _ capture_eqb_sound) in Ec. apply (list_eqb_sound _ str_eqb_sound) in Eh.
  destruct (written_fields q w Ew) as [_ [Cw Hw]].
  rewrite <- (written_sound H Hfvp q w Ew db Hwf params t).
  apply (answers_by_nf p w N1 N2); try congruence; rewrite Hw; exact Eq.
Qed.

End Main.
