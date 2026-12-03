(** * A verified normaliser: surface CQ to CQ_NF

    [normalize : sprogram -> nres CQ.program] realises [cq::normal::normalize]
    (languages/cq-lang-cq/src/normal.rs:126-279) for the non-aggregate
    fragment, and [normalize_sound] proves that the CQ_NF program it returns
    has the answers of the surface program ([Surface.sanswers_den]).

    Passes, as in Rust:
    - A-Capture (normal.rs:451-516): the top-level query-closed [let]/[if]
      found in dependency order ([capture_positions]) become host captures.
    - Atom canonicalisation (normal.rs:640-704, rules A-Variable, A-Repeat,
      A-Wildcard, A-Closed, A-Local): the first occurrence of a name stays, a
      repeat becomes a fresh column plus an identity, [_] a fresh column, a
      query-closed operand a fresh column plus [where k == @(e)], any other
      computed operand a fresh column plus [let v = e] and [k = v].
      A-Prefix (a computed operand that reads no binder of its own atom
      becomes [let k = e] before the atom) is realised as A-Local: the two
      have the same meaning, and the validator compares meanings; the fresh
      names that reach the captures and the head are drawn exactly as in Rust.
    - [where] (constraint.rs:24-298, blocks.rs:226-277): the parser's relational
      normalisations (empty/literal membership, [in a..b], [&&]/[||],
      [compact_bounds], [literal_membership]), then scope resolution (a bound
      query name is a variable, any other name a closed host operand), then
      [append_resolved] (a one-branch conjunction becomes several items, an
      equality between a variable and a variable or literal an identity).
    - A-CaptureRef (normal.rs:518-567): a query-closed [let]/[if] in a branch
      becomes a capture [__cq_c_n] read by the branch.
    - Head (normal.rs:237-260): a computed head operand, or a name bound by
      neither the body nor a capture, becomes a fresh name bound by a final
      [let], or by a capture when it is query-closed.

    Not realised: A-Alias ([solve_aliases]) only renames relational
    equalities between generators away; the validator compares meanings, so
    the unsolved equality is kept.  A-Domain and aggregation are out of the
    fragment (the surface syntax has no form for them).

    Every resolution the proof relies on is checked by [normalize] itself
    (scope of names, closedness of host operands, freshness of generated
    names, distinct capture binders, capture dependency order); a failed check
    is an [NErr] with a reason, never a guess. *)

From Stdlib Require Import List String Bool Ascii Arith Lia.
Import ListNotations.
From MiniLinq Require Import Premises Rows Relational Group Surface.
From MiniLinq Require CQ.


Inductive nres (A : Type) : Type :=
| NOk (a : A)
| NErr (msg : string).
Arguments NOk {A} a.
Arguments NErr {A} msg.

Definition nbind {A B} (m : nres A) (f : A -> nres B) : nres B :=
  match m with NOk a => f a | NErr s => NErr s end.

Notation "x <-- m ;;; k" := (nbind m (fun x => k))
  (at level 61, m at next level, right associativity).

Lemma nbind_ok {A B} (m : nres A) (f : A -> nres B) b :
  nbind m f = NOk b -> exists a, m = NOk a /\ f a = NOk b.
Proof. destruct m; simpl; eauto; discriminate. Qed.

Definition nguard (b : bool) (msg : string) : nres unit := if b then NOk tt else NErr msg.

Lemma nguard_ok b msg u : nguard b msg = NOk u -> b = true.
Proof. destruct b; simpl; auto; discriminate. Qed.

Fixpoint nmap {A B} (f : A -> nres B) (l : list A) : nres (list B) :=
  match l with
  | [] => NOk []
  | x :: l' => y <-- f x ;;; ys <-- nmap f l' ;;; NOk (y :: ys)
  end.

(** ** Names *)

Fixpoint nat_str_aux (fuel n : nat) (acc : string) : string :=
  match fuel with
  | O => acc
  | S f =>
      let acc' := String (ascii_of_nat (48 + n mod 10)) acc in
      match n / 10 with O => acc' | m => nat_str_aux f m acc' end
  end.

Definition nat_str (n : nat) : string := nat_str_aux (S n) n EmptyString.

(** [fresh] (normal.rs:798-805): [__cq_<clause>_<argument>], extended with
    [_] until unused. *)
Fixpoint fresh_loop (fuel : nat) (name : string) (N : list string) : option string :=
  match fuel with
  | O => None
  | S f => if mem name N then fresh_loop f (name ++ "_") N else Some name
  end.

Definition fresh_key (N : list string) (clause arg : nat) : nres (string * list string) :=
  match fresh_loop (S (List.length N)) ("__cq_" ++ nat_str clause ++ "_" ++ nat_str arg) N with
  | Some k => NOk (k, k :: N)
  | None => NErr "no fresh name"
  end.

(** [fresh_capture] (normal.rs:770-778): the [m]-th allocated capture name is
    the [m]-th [__cq_c_<n>] unused by the program (generated column names
    never have this shape). *)
Fixpoint cap_scan (fuel n m : nat) (N0 : list string) : option string :=
  match fuel with
  | O => None
  | S f =>
      let c := String.append "__cq_c_" (nat_str n) in
      if mem c N0 then cap_scan f (S n) m N0
      else match m with O => Some c | S m' => cap_scan f (S n) m' N0 end
  end.

Definition cap_name (N0 : list string) (m : nat) : nres string :=
  match cap_scan (S (m + List.length N0)) 0 m N0 with
  | Some c => NOk c
  | None => NErr "no fresh capture name"
  end.

Fixpoint nodupb (l : list string) : bool :=
  match l with [] => true | x :: l' => negb (mem x l') && nodupb l' end.

Definition disjointb (a b : list string) : bool := forallb (fun x => negb (mem x b)) a.

(** ** Surface name sets *)

Section Names.
Context {V Rust : Type} (H : Host V Rust).

Definition sterm_names (t : sterm V Rust) : list string :=
  match t with SName x => [x] | SLit _ => [] | SExpr e => rust_fv H e end.

Fixpoint spred_names (p : spred V Rust) : list string :=
  match p with
  | SCmp l _ r => sterm_names l ++ sterm_names r
  | SIn t ts => sterm_names t ++ flat_map sterm_names ts
  | SRange t lo hi _ => sterm_names t ++ sterm_names lo ++ sterm_names hi
  | SAnd p q | SOr p q => spred_names p ++ spred_names q
  end.

Definition sarg_names (a : sarg V Rust) : list string :=
  match a with SAName x => [x] | SAExpr e => rust_fv H e | _ => [] end.

Definition opt_names (x : option string) : list string :=
  match x with Some x => [x] | None => [] end.

Fixpoint sitem_names (i : sitem V Rust) : list string :=
  match i with
  | SAtom _ args | SNeg _ args => flat_map sarg_names args
  | SWhere p => spred_names p
  | SIf e => rust_fv H e
  | SLet x e | SFor x e => opt_names x ++ rust_fv H e
  | SBlock _ bs => flat_map (flat_map sitem_names) bs
  end.

(** Every name bound anywhere inside an item (nested branches included). *)
Fixpoint deep_binders (i : sitem V Rust) : list string :=
  match i with
  | SBlock _ bs => flat_map (flat_map deep_binders) bs
  | _ => sbinders i
  end.

Definition shead_names (a : shead_arg Rust) : list string :=
  match a with
  | SHName x | SHAgg _ (Some (SHName x)) => [x]
  | SHExpr e | SHAgg _ (Some (SHExpr e)) => rust_fv H e
  | SHAgg _ _ => []
  end.

Definition cap_binder (c : capture V Rust) : list string :=
  match c with CapLet x _ => [x] | CapGuard _ => [] end.

Definition cap_expr (c : capture V Rust) : Rust :=
  match c with CapLet _ e | CapGuard e => e end.

Definition cap_names (c : capture V Rust) : list string := cap_binder c ++ rust_fv H (cap_expr c).

(** All names of a surface query: the set every name it reads or binds is in. *)
Definition squery_names (q : squery V Rust) : list string :=
  flat_map sitem_names (sbody q) ++ flat_map shead_names (shead q) ++ flat_map cap_names (scaptures q).

(** Each capture reads only binders of earlier captures (or outside names). *)
Fixpoint caps_closedb (cs : list (capture V Rust)) : bool :=
  match cs with
  | [] => true
  | c :: cs' => disjointb (rust_fv H (cap_expr c)) (flat_map cap_binder cs) && caps_closedb cs'
  end.

End Names.

(** ** [where]: the parser's relational normalisation (constraint.rs) *)

(** [cq_syntax::Constraint] before scope resolution: the left operand is a
    name ([require_variable], constraint.rs:288-297). *)
Inductive scons (V Rust : Type) : Type :=
| SCCmp (x : string) (c : comparison) (r : sterm V Rust)
| SCBetween (x : string) (lo hi : sterm V Rust)
| SCIn (x : string) (lits : list V)
| SCOr (bs : list (list (scons V Rust))).
Arguments SCCmp {V Rust} x c r.
Arguments SCBetween {V Rust} x lo hi.
Arguments SCIn {V Rust} x lits.
Arguments SCOr {V Rust} bs.

Section Parse.
Context {V Rust : Type}.
Notation sterm := (sterm V Rust).
Notation scons := (scons V Rust).

Definition sc_conj (c : scons) : list scons :=
  match c with SCOr [b] => b | c => [c] end.

Definition sc_branches (c : scons) : list (list scons) :=
  match c with SCOr bs => bs | c => [[c]] end.

(** [compact_bounds] (constraint.rs:196-228): [x >= a] directly followed by
    [x <= b] is [x between a and b]. *)
Fixpoint compact (l : list scons) : list scons :=
  match l with
  | [] => []
  | c :: rest =>
      match c, rest with
      | SCCmp x CGe lo, SCCmp y CLe hi :: rest' =>
          if String.eqb x y then SCBetween x lo hi :: compact rest' else c :: compact rest
      | _, _ => c :: compact rest
      end
  end.

(** [literal_membership] (constraint.rs:230-268). *)
Definition lm_item (b : list scons) : option (string * list V) :=
  match b with
  | [SCCmp x CEq (SLit v)] => Some (x, [v])
  | [SCIn x vs] => Some (x, vs)
  | _ => None
  end.

Fixpoint lm (bs : list (list scons)) : option (string * list V) :=
  match bs with
  | [] => None
  | [b] => lm_item b
  | b :: bs' =>
      match lm_item b, lm bs' with
      | Some (x, vs), Some (y, ws) => if String.eqb x y then Some (x, vs ++ ws) else None
      | _, _ => None
      end
  end.

Definition litmem (bs : list (list scons)) : scons :=
  match lm bs with Some (x, vs) => SCIn x vs | None => SCOr bs end.

Fixpoint all_lits (ts : list sterm) : option (list V) :=
  match ts with
  | [] => Some []
  | SLit v :: ts' => match all_lits ts' with Some vs => Some (v :: vs) | None => None end
  | _ => None
  end.

(** [predicate] / [boolean] (constraint.rs:44-194). *)
Fixpoint parse_pred (p : spred V Rust) : nres scons :=
  match p with
  | SCmp (SName x) c r => NOk (SCCmp x c r)
  | SIn (SName x) ts =>
      match ts with
      | [] => NOk (SCCmp x CNe (SName x))
      | _ =>
          match all_lits ts with
          | Some vs => NOk (SCIn x vs)
          | None =>
              match ts with
              | [u] => NOk (SCCmp x CEq u)
              | _ => NOk (SCOr (map (fun u => [SCCmp x CEq u]) ts))
              end
          end
      end
  | SRange (SName x) lo hi true => NOk (SCBetween x lo hi)
  | SRange (SName x) lo hi false => NOk (SCOr [[SCCmp x CGe lo; SCCmp x CLt hi]])
  | SAnd p q =>
      a <-- parse_pred p ;;; b <-- parse_pred q ;;; NOk (SCOr [compact (sc_conj a ++ sc_conj b)])
  | SOr p q =>
      a <-- parse_pred p ;;; b <-- parse_pred q ;;; NOk (litmem (sc_branches a ++ sc_branches b))
  | _ => NErr "the left operand of `where` must be a query variable"
  end.

End Parse.

(** ** The translation *)

(** One argument position of a canonicalised atom. *)
Inductive apos (V Rust : Type) : Type :=
| PName (x : string)                    (* A-Variable: first occurrence *)
| PRep (x k : string)                   (* A-Repeat: [R(.., k, ..), x = k] *)
| PLit (c : V)                          (* literal restriction *)
| PWild (k : string)                    (* A-Wildcard *)
| PClosed (k : string) (e : Rust)       (* A-Closed: [where k == @(e)] *)
| PLoc (k v : string) (e : Rust).       (* A-Local / A-Prefix: [let v = e, k = v] *)
Arguments PName {V Rust} x.
Arguments PRep {V Rust} x k.
Arguments PLit {V Rust} c.
Arguments PWild {V Rust} k.
Arguments PClosed {V Rust} k e.
Arguments PLoc {V Rust} k v e.

Section Translate.
Context {V Rust : Type} (H : Host V Rust) (rvar : string -> Rust).

Notation item := (CQ.item V Rust).
Notation sitem := (sitem V Rust).
Notation fv := (rust_fv H).

Definition pos_arg (p : apos V Rust) : CQ.atom_arg V Rust :=
  match p with
  | PName x => CQ.AVar x
  | PLit c => CQ.ALit c
  | PRep _ k | PWild k | PClosed k _ | PLoc k _ _ => CQ.AVar k
  end.

Definition pos_avar (p : apos V Rust) : list string :=
  match p with
  | PName x => [x]
  | PLit _ => []
  | PRep _ k | PWild k | PClosed k _ | PLoc k _ _ => [k]
  end.

Definition pos_post (p : apos V Rust) : list item :=
  match p with
  | PRep x k => [CQ.Identity (Equality x (EVar k))]
  | PClosed k e => [CQ.Where (Compare (TVar k) CEq (TClosed e))]
  | PLoc k v e => [CQ.Let v e; CQ.Identity (Equality k (EVar v))]
  | _ => []
  end.

Definition pos_src (p : apos V Rust) : sarg V Rust :=
  match p with
  | PName x | PRep x _ => SAName x
  | PLit c => SALit c
  | PWild _ => SAWild
  | PClosed _ e | PLoc _ _ e => SAExpr e
  end.

Definition pos_gen (p : apos V Rust) : list string :=
  match p with
  | PRep _ k | PWild k | PClosed k _ => [k]
  | PLoc k v _ => [k; v]
  | _ => []
  end.

Definition pos_names (p : apos V Rust) : list string :=
  match p with PName x | PRep x _ => [x] | _ => [] end.

(** The atom scan of normal.rs:640-704.  [logical]: the query binders of this
    body (closedness, CQ-Closed); [local]: this atom's names not bound before
    it (A-Prefix). *)
Fixpoint scan (N : list string) (clause pos : nat) (logical local seen : list string)
    (args : list (sarg V Rust)) : nres (list (apos V Rust) * list string) :=
  match args with
  | [] => NOk ([], N)
  | a :: args' =>
      match a with
      | SAName x =>
          if mem x seen then
            kN <-- fresh_key N clause pos ;;;
            r <-- scan (snd kN) clause (S pos) logical local seen args' ;;;
            NOk (PRep x (fst kN) :: fst r, snd r)
          else
            r <-- scan N clause (S pos) logical local (x :: seen) args' ;;;
            NOk (PName x :: fst r, snd r)
      | SALit c =>
          r <-- scan N clause (S pos) logical local seen args' ;;;
          NOk (PLit c :: fst r, snd r)
      | SAWild =>
          kN <-- fresh_key N clause pos ;;;
          r <-- scan (snd kN) clause (S pos) logical local (fst kN :: seen) args' ;;;
          NOk (PWild (fst kN) :: fst r, snd r)
      | SAExpr e =>
          kN <-- fresh_key N clause pos ;;;
          let k := fst kN in
          if disjointb (fv e) logical then
            r <-- scan (snd kN) clause (S pos) logical local (k :: seen) args' ;;;
            NOk (PClosed k e :: fst r, snd r)
          else if disjointb (fv e) local then
            r <-- scan (snd kN) clause (S pos) logical local (k :: seen) args' ;;;
            NOk (PLoc k ("%" ++ k) e :: fst r, snd r)
          else
            vN <-- fresh_key (snd kN) clause pos ;;;
            r <-- scan (snd vN) clause (S pos) logical local (k :: seen) args' ;;;
            NOk (PLoc k (fst vN) e :: fst r, snd r)
      end
  end.

(** Reads of a hoisted capture name happen only after its [let]. *)
Definition validb (Bs K xs : list string) : bool :=
  forallb (fun x => implb (mem x K) (mem x Bs)) xs.

(** A host-evaluated operand: it reads hoisted names already bound, and no
    other bound query name. *)
Definition hostb (Bs K xs : list string) : bool :=
  forallb (fun x => if mem x K then mem x Bs else negb (mem x Bs)) xs.

Definition pos_ok (Bs Bsa K : list string) (p : apos V Rust) : bool :=
  match p with
  | PClosed _ e => hostb Bsa K (fv e)
  | PLoc _ _ e => validb Bsa K (fv e)
  | _ => true
  end.

(** Scope resolution of a [where] operand (blocks.rs:239-262, constraint.rs:349-356). *)
Definition res_name (Bs K : list string) (x : string) : nres (term V Rust) :=
  if mem x K then
    (if mem x Bs then NOk (TClosed (rvar x)) else NErr ("capture `" ++ x ++ "` read before its binding"))
  else if mem x Bs then NOk (TVar x) else NOk (TClosed (rvar x)).

Definition res_term (Bs K : list string) (t : sterm V Rust) : nres (term V Rust) :=
  match t with
  | SName x => res_name Bs K x
  | SLit v => NOk (TLit v)
  | SExpr e =>
      if hostb Bs K (fv e) then NOk (TClosed e)
      else NErr "closed operand depends on a query variable"
  end.

Definition res_left (Bs K : list string) (x : string) : nres (term V Rust) :=
  if mem x K || mem x Bs then res_name Bs K x
  else NErr ("relational constraint uses `" ++ x ++ "` before it is bound").

Fixpoint res_cons (Bs K : list string) (c : scons V Rust) : nres (constraint V Rust) :=
  match c with
  | SCCmp x op r => l <-- res_left Bs K x ;;; r' <-- res_term Bs K r ;;; NOk (Compare l op r')
  | SCBetween x lo hi =>
      t <-- res_left Bs K x ;;; l <-- res_term Bs K lo ;;; u <-- res_term Bs K hi ;;;
      NOk (Between t l u)
  | SCIn x vs => t <-- res_left Bs K x ;;; NOk (Member t vs)
  | SCOr bs => bs' <-- nmap (nmap (res_cons Bs K)) bs ;;; NOk (Or bs')
  end.

Definition flipc (c : comparison) : comparison :=
  match c with CLt => CGt | CLe => CGe | CGt => CLt | CGe => CLe | c => c end.

Definition top_var (top : list string) (t : term V Rust) : bool :=
  match t with TVar x => mem x top | _ => false end.

(** A-Domain's comparison orientation (domain.rs:220-250), applied to every
    [where] predicate even without code domains: a comparison whose right
    operand is a top-level query variable and whose left is not is mirrored. *)
Fixpoint canon (top : list string) (c : constraint V Rust) : constraint V Rust :=
  match c with
  | Compare l op r =>
      if top_var top l then c else if top_var top r then Compare r (flipc op) l else c
  | Or bs => Or (map (map (canon top)) bs)
  | c => c
  end.

(** [append_resolved] (blocks.rs:265-277), then [canon]. *)
Fixpoint to_items (top : list string) (c : constraint V Rust) : list item :=
  match c with
  | Or [b] => (fix go (l : list (constraint V Rust)) : list item :=
                 match l with [] => [] | c :: l' => to_items top c ++ go l' end) b
  | Compare (TVar x) CEq (TVar y) => [CQ.Identity (Equality x (EVar y))]
  | Compare (TVar x) CEq (TLit v) => [CQ.Identity (Equality x (ELit v))]
  | c => [CQ.Where (canon top c)]
  end.

Definition neg_arg (Bs K : list string) (a : sarg V Rust) : nres (CQ.neg_arg V Rust) :=
  match a with
  | SAWild => NOk CQ.NWild
  | SALit v => NOk (CQ.NTerm (TLit v))
  | SAName x => t <-- res_name Bs K x ;;; NOk (CQ.NTerm t)
  | SAExpr _ => NErr "negation arguments are bound variables, host names, literals or `_`"
  end.

Definition binder_name (x : option string) : string :=
  match x with Some x => x | None => "_" end.

(** Captures a branch item would produce (A-CaptureRef), counted ahead so
    nested captures get the names Rust gives them (post-order). *)
Fixpoint caps_of (logical : list string) (inbranch : bool) (i : sitem) {struct i} : nat :=
  match i with
  | SIf e | SLet _ e => if inbranch && disjointb (fv e) logical then 1 else 0
  | SBlock _ bs =>
      list_sum (map (fun b => let lb := logical ++ flat_map sbinders b in
                              list_sum (map (caps_of lb true) b)) bs)
  | _ => 0
  end.

Definition own_caps (logical : list string) (b : list sitem) : nat :=
  List.length (filter (fun i => match i with
                                | SIf e | SLet _ e => disjointb (fv e) logical
                                | _ => false end) b).

Record ctx : Type := Ctx {
  c_decls : list decl;      (* input declarations *)
  c_R : list string;        (* every surface name *)
  c_K : list string;        (* hoisted capture names *)
  c_N0 : list string;       (* the names the program mentions *)
  c_top : list string;      (* the top-level query binders (A-Domain's [logical]) *)
}.

(** Translation state: used names, the running capture counter, the own
    counter of the current branch, and the produced branch captures. *)
Record tstate : Type := TS {
  t_N : list string;
  t_m : nat;
  t_o : nat;
  t_caps : list (nat * capture V Rust);
}.

Definition atom_items (R : string) (ps : list (apos V Rust)) : list item :=
  CQ.Positive R (map pos_arg ps) :: flat_map pos_post ps.

Definition binders_out (out : list item) : list string := flat_map CQ.item_binders out.

(** Interface agreement of a block on surface names other than hoisted ones. *)
Definition same_on (R K a b : list string) : bool :=
  forallb (fun x => implb (mem x R && negb (mem x K)) (Bool.eqb (mem x a) (mem x b))) R.

Definition item_fn : Type :=
  list string -> list string -> tstate -> nat -> sitem -> nres (list item * tstate).

(** The translation of a body, given the translation of one item. *)
Fixpoint n_body_with (F : item_fn) (b : list sitem) (Bs Bn : list string) (st : tstate) (clause : nat)
    : nres (list item * tstate) :=
  match b with
  | [] => NOk ([], st)
  | i :: b' =>
      r1 <-- F Bs Bn st clause i ;;;
      r2 <-- n_body_with F b' (Bs ++ sbinders i) (Bn ++ binders_out (fst r1)) (snd r1) (S clause) ;;;
      NOk (fst r1 ++ fst r2, snd r2)
  end.

(** The branches of a block: each is a body with its own query binders;
    its own branch captures are numbered after those of its nested blocks. *)
Fixpoint n_branches_with (F : list string -> item_fn) (logical Bs Bn : list string)
    (bs : list (list sitem)) (st : tstate) : nres (list (list item) * tstate) :=
  match bs with
  | [] => NOk ([], st)
  | b :: bs' =>
      let lb := logical ++ flat_map sbinders b in
      let total := list_sum (map (caps_of lb true) b) in
      let own := own_caps lb b in
      let st0 := TS (t_N st) (t_m st) (t_m st + (total - own)) (t_caps st) in
      rb <-- n_body_with (F lb) b Bs Bn st0 0 ;;;
      let st1 := TS (t_N (snd rb)) (t_o (snd rb)) (t_o st) (t_caps (snd rb)) in
      rs <-- n_branches_with F logical Bs Bn bs' st1 ;;;
      NOk (fst rb :: fst rs, snd rs)
  end.

Fixpoint n_item (cx : ctx) (logical : list string) (inbranch : bool) (Bs Bn : list string)
    (st : tstate) (clause : nat) (i : sitem) {struct i} : nres (list item * tstate) :=
  let R := c_R cx in
  let K := c_K cx in
  match i with
  | SAtom rel args =>
      match assoc (c_decls cx) rel with
      | None => NErr ("undeclared input relation " ++ rel)
      | Some cols =>
          _ <-- nguard (Nat.eqb (List.length cols) (List.length args)) ("arity of " ++ rel) ;;;
          let names := sbinders (SAtom rel args) in
          let local := filter (fun x => negb (mem x Bs)) names in
          r <-- scan (t_N st) clause 0 logical local [] args ;;;
          let ps := fst r in
          let gens := flat_map pos_gen ps in
          _ <-- nguard (disjointb names K) "a hoisted capture name is an atom variable" ;;;
          _ <-- nguard (disjointb gens R && disjointb gens Bn &&
                        nodupb (flat_map pos_avar ps ++
                                flat_map (fun p => match p with PLoc _ v _ => [v] | _ => [] end) ps))
                       "generated atom names are not fresh" ;;;
          _ <-- nguard (forallb (pos_ok Bs (Bs ++ names) K) ps) "atom operand scope" ;;;
          NOk (atom_items rel ps, TS (snd r) (t_m st) (t_o st) (t_caps st))
      end
  | SNeg rel args =>
      match assoc (c_decls cx) rel with
      | None => NErr ("undeclared input relation " ++ rel)
      | Some cols =>
          _ <-- nguard (Nat.eqb (List.length cols) (List.length args)) ("arity of " ++ rel) ;;;
          nargs <-- nmap (neg_arg Bs K) args ;;;
          NOk ([CQ.Negation rel nargs], st)
      end
  | SWhere p =>
      c <-- parse_pred p ;;; c' <-- res_cons Bs K c ;;; NOk (to_items (c_top cx) c', st)
  | SIf e =>
      if inbranch && disjointb (fv e) logical then
        c <-- cap_name (c_N0 cx) (t_o st) ;;;
        _ <-- nguard (hostb Bs K (fv e) && negb (mem c R) && negb (mem c Bn)) "branch capture scope" ;;;
        NOk ([CQ.Filter (rvar c)],
             TS (t_N st) (t_m st) (S (t_o st)) (t_caps st ++ [(t_o st, CapLet c e)]))
      else
        _ <-- nguard (validb Bs K (fv e)) "guard reads a capture before its binding" ;;;
        NOk ([CQ.Filter e], st)
  | SLet x e =>
      _ <-- nguard (negb (mem (binder_name x) K)) "let rebinds a hoisted capture" ;;;
      if inbranch && disjointb (fv e) logical then
        c <-- cap_name (c_N0 cx) (t_o st) ;;;
        _ <-- nguard (hostb Bs K (fv e) && negb (mem c R) && negb (mem c Bn)) "branch capture scope" ;;;
        NOk ([CQ.Let (binder_name x) (rvar c)],
             TS (t_N st) (t_m st) (S (t_o st)) (t_caps st ++ [(t_o st, CapLet c e)]))
      else
        _ <-- nguard (validb Bs K (fv e)) "let reads a capture before its binding" ;;;
        NOk ([CQ.Let (binder_name x) e], st)
  | SFor x e =>
      _ <-- nguard (negb (mem (binder_name x) K) && validb Bs K (fv e)) "for scope" ;;;
      NOk ([CQ.For (binder_name x) e], st)
  | SBlock k bs =>
      r <-- n_branches_with (fun lb => n_item cx lb true) logical Bs Bn bs st ;;;
      let bs' := fst r in
      let Cs := CQ.common (map (flat_map sbinders) bs) in
      let Cn := CQ.common (map binders_out bs') in
      _ <-- nguard (Nat.ltb 1 (List.length bs) && disjointb Cn K && same_on R K Cn Cs)
                   "block interface" ;;;
      NOk ([CQ.Block k bs'], snd r)
  end.

(** A-Capture (normal.rs:455-499). *)
Fixpoint remove_nth {A} (n : nat) (l : list A) : list A :=
  match l, n with
  | [], _ => []
  | _ :: l', O => l'
  | x :: l', S n' => x :: remove_nth n' l'
  end.

Definition capturable (current : list sitem) (j : nat) (i : sitem) : bool :=
  let logical := flat_map sbinders current in
  match i with
  | SIf e => disjointb (fv e) logical
  | SLet x e =>
      disjointb (fv e) logical &&
      match x with
      | Some x => negb (mem x (flat_map sbinders (remove_nth j current)))
      | None => true
      end
  | _ => false
  end.

Fixpoint find_capturable (current : list sitem) (j : nat) (rest : list sitem) : option nat :=
  match rest with
  | [] => None
  | i :: rest' => if capturable current j i then Some j else find_capturable current (S j) rest'
  end.

Fixpoint capture_loop (fuel : nat) (remaining : list (nat * sitem)) : list nat :=
  match fuel with
  | O => []
  | S f =>
      match find_capturable (map snd remaining) 0 (map snd remaining) with
      | None => []
      | Some j =>
          match nth_error remaining j with
          | Some (p, _) => p :: capture_loop f (remove_nth j remaining)
          | None => []
          end
      end
  end.

Definition capture_positions (b : list sitem) : list nat :=
  capture_loop (S (List.length b)) (combine (seq 0 (List.length b)) b).

Definition hoist_capture (i : sitem) : option (capture V Rust) :=
  match i with
  | SIf e => Some (CapGuard e)
  | SLet x e => Some (CapLet (binder_name x) e)
  | _ => None
  end.

Fixpoint hoisted_caps (b : list sitem) (ps : list nat) : nres (list (capture V Rust)) :=
  match ps with
  | [] => NOk []
  | p :: ps' =>
      match nth_error b p with
      | Some i =>
          match hoist_capture i with
          | Some c => cs <-- hoisted_caps b ps' ;;; NOk (c :: cs)
          | None => NErr "hoisted item is neither a let nor a guard"
          end
      | None => NErr "hoisted position"
      end
  end.

(** The top-level body: hoisted items produce no clause; the others are
    translated with their post-hoist clause index. *)
Fixpoint n_top (cx : ctx) (logical : list string) (hoisted : list nat) (Bs Bn : list string)
    (st : tstate) (index clause : nat) (b : list sitem) : nres (list item * tstate * list string * list string) :=
  match b with
  | [] => NOk ([], st, Bs, Bn)
  | i :: b' =>
      if existsb (Nat.eqb index) hoisted then
        match i with
        | SLet x e =>
            _ <-- nguard (hostb Bs (c_K cx) (rust_fv H e)) "hoisted let scope" ;;;
            n_top cx logical hoisted (Bs ++ sbinders i) Bn st (S index) clause b'
        | SIf e =>
            _ <-- nguard (hostb Bs (c_K cx) (rust_fv H e)) "hoisted guard scope" ;;;
            n_top cx logical hoisted Bs Bn st (S index) clause b'
        | _ => NErr "hoisted item is neither a let nor a guard"
        end
      else
        _ <-- nguard (disjointb (deep_binders i) (c_K cx)) "a hoisted capture name is rebound" ;;;
        r1 <-- n_item cx logical false Bs Bn st clause i ;;;
        r2 <-- n_top cx logical hoisted (Bs ++ sbinders i) (Bn ++ binders_out (fst r1)) (snd r1) (S index) (S clause) b' ;;;
        let '(out, st', Bs', Bn') := r2 in
        NOk (fst r1 ++ out, st', Bs', Bn')
  end.

(** The head (normal.rs:237-260). *)
Definition head_expr (a : shead_arg Rust) : Rust :=
  match a with SHName x => rvar x | SHExpr e => e | SHAgg _ _ => rvar "" end.

Definition head_keep (Bs K captured : list string) (a : shead_arg Rust) : bool :=
  match a with
  | SHName x => (mem x Bs && negb (mem x K)) || mem x captured
  | _ => false
  end.

(** Each head argument comes with the head position that names its fresh
    binder ([fresh(names, body.len(), position)], normal.rs:200, 245). *)
Fixpoint n_head (cx : ctx) (logical captured : list string) (Bs Bn : list string) (N : list string)
    (len : nat) (hd : list (nat * shead_arg Rust))
    : nres (list string * list item * list (capture V Rust) * list string) :=
  match hd with
  | [] => NOk ([], [], [], N)
  | (pos, a) :: hd' =>
      let K := c_K cx in
      match a, head_keep Bs K captured a with
      | SHAgg _ _, _ => NErr "aggregate head argument"
      | SHName x, true =>
          _ <-- nguard (validb Bs K [x]) "head reads a capture before its binding" ;;;
          r <-- n_head cx logical captured Bs Bn N len hd' ;;;
          let '(names, lets, caps, N') := r in
          NOk (x :: names, lets, caps, N')
      | _, _ =>
          let e := head_expr a in
          kN <-- fresh_key N len pos ;;;
          let k := fst kN in
          _ <-- nguard (negb (mem k (c_R cx)) && negb (mem k Bn)) "head name is not fresh" ;;;
          if disjointb (rust_fv H e) logical then
            _ <-- nguard (hostb Bs K (rust_fv H e)) "closed head operand scope" ;;;
            r <-- n_head cx logical captured Bs (Bn ++ [k]) (snd kN) len hd' ;;;
            let '(names, lets, caps, N') := r in
            NOk (k :: names, lets, CapLet k e :: caps, N')
          else
            _ <-- nguard (validb Bs K (rust_fv H e)) "head operand scope" ;;;
            r <-- n_head cx logical captured Bs (Bn ++ [k]) (snd kN) len hd' ;;;
            let '(names, lets, caps, N') := r in
            NOk (k :: names, CQ.Let k e :: lets, caps, N')
      end
  end.

Fixpoint insert_cap (c : nat * capture V Rust) (l : list (nat * capture V Rust)) : list (nat * capture V Rust) :=
  match l with
  | [] => [c]
  | d :: l' => if Nat.leb (fst c) (fst d) then c :: l else d :: insert_cap c l'
  end.

Definition sort_caps (l : list (nat * capture V Rust)) : list (capture V Rust) :=
  map snd (fold_right insert_cap [] l).

Definition decl_names (ds : list decl) : list string := flat_map (fun d => fst d :: snd d) ds.

(** The fresh names of the aggregate results, drawn before an argument's
    own binder at the same position (normal.rs:200, 214). *)
Fixpoint burn_names (N : list string) (len : nat) (ps : list nat) : nres (list string) :=
  match ps with
  | [] => NOk N
  | p :: ps' => kN <-- fresh_key N len p ;;; burn_names (snd kN) len ps'
  end.

(** [normalize_with sp hd burn]: [sp] with the positioned head [hd], after
    drawing the fresh names at the positions [burn]. *)
Definition normalize_with (sp : sprogram V Rust) (hd : list (nat * shead_arg Rust)) (burn : list nat)
  : nres (CQ.program V Rust) :=
  let q := squery_of sp in
  let body := sbody q in
  let R := squery_names H q in
  let positions := capture_positions body in
  hc <-- hoisted_caps body positions ;;;
  let K := flat_map cap_binder (filter (fun c => match c with CapLet x _ => negb (String.eqb x "_") | _ => false end) hc) in
  let post := map snd (filter (fun p => negb (existsb (Nat.eqb (fst p)) positions))
                              (combine (seq 0 (List.length body)) body)) in
  let logical := flat_map sbinders post in
  let N0 := R ++ decl_names (sdecls sp) ++ [shead_rel q] in
  let cx := Ctx (sinputs sp) R K N0 logical in
  _ <-- nguard (negb (mem "_" R) && forallb (fun x => mem x R) K) "`_` is a name" ;;;
  r <-- n_top cx logical positions [] [] (TS N0 0 0 []) 0 0 body ;;;
  let '(items, st, Bs, Bn) := r in
  let captured := flat_map cap_binder (scaptures q) ++ K in
  _ <-- nguard (forallb (fun x => mem x R) (flat_map (shead_names H) (map snd hd))) "head name outside the query" ;;;
  N1 <-- burn_names (t_N st) (List.length body) burn ;;;
  rh <-- n_head cx logical captured Bs Bn N1 (List.length body) hd ;;;
  let '(names, lets, hcaps, _) := rh in
  let rest := hc ++ sort_caps (t_caps st) ++ hcaps in
  let all := scaptures q ++ rest in
  _ <-- nguard (nodupb (flat_map cap_binder all)) "capture binders are not distinct" ;;;
  _ <-- nguard (caps_closedb H all) "a capture reads a later capture" ;;;
  _ <-- nguard (forallb (fun x => mem x K || String.eqb x "_" || negb (mem x R)) (flat_map cap_binder rest))
               "a generated capture name is a program name" ;;;
  _ <-- nguard (forallb (fun c => match c with CapLet _ _ => true | CapGuard _ => false end)
                        (sort_caps (t_caps st) ++ hcaps))
               "a generated capture is a guard" ;;;
  NOk (CQ.Program (sinputs sp) (CQ.Query names (items ++ lets) all)).

Definition normalize (sp : sprogram V Rust) : nres (CQ.program V Rust) :=
  let hd := shead (squery_of sp) in
  if sgrouped hd then NErr "aggregate head"
  else normalize_with sp (combine (seq 0 (List.length hd)) hd) [].

(** Where A-Domain continues ([Domain.adom], normal.rs:169-174): the names
    the program mentions ([fresh_capture] avoids them), the number of branch
    captures drawn so far (the next capture is the [m]-th fresh name), and
    the number of captures before the head's.  Recomputed from the same
    passes as [normalize_with]; no proof depends on these numbers (a wrong
    count only renames or reorders captures, which the validator's
    syntactic capture comparison then refuses). *)
Definition normalize_info (sp : sprogram V Rust) : list string * nat * nat :=
  let q := squery_of sp in
  let body := sbody q in
  let R := squery_names H q in
  let positions := capture_positions body in
  let N0 := R ++ decl_names (sdecls sp) ++ [shead_rel q] in
  match hoisted_caps body positions with
  | NErr _ => (N0, 0, 0)
  | NOk hc =>
      let K := flat_map cap_binder (filter (fun c => match c with CapLet x _ => negb (String.eqb x "_") | _ => false end) hc) in
      let post := map snd (filter (fun p => negb (existsb (Nat.eqb (fst p)) positions))
                                  (combine (seq 0 (List.length body)) body)) in
      let logical := flat_map sbinders post in
      let cx := Ctx (sinputs sp) R K N0 logical in
      match n_top cx logical positions [] [] (TS N0 0 0 []) 0 0 body with
      | NOk (_, st, _, _) =>
          (N0, List.length (t_caps st), List.length (scaptures q) + List.length hc + List.length (t_caps st))
      | NErr _ => (N0, 0, 0)
      end
  end.

(** A grouped head (normal.rs:176-236): the query whose head is the tuple
    columns of [Surface.sgroup], with the aggregate results' fresh names
    drawn first; and its key and head columns.  An empty key list with a
    hoisted [if] capture is refused: IF-Capture gates the whole answer
    there (ir_cq.tex:199, cq-print/src/lib.rs:207-212), where the written
    order would give the one global row (certify/README.md, findings). *)
Fixpoint agg_positions (j : nat) (hd : list (shead_arg Rust)) : list nat :=
  match hd with
  | [] => []
  | a :: hd' => if is_agg a then j :: agg_positions (S j) hd' else agg_positions (S j) hd'
  end.

Definition is_caplet (c : capture V Rust) : bool := match c with CapLet _ _ => true | CapGuard _ => false end.

Definition normalize_g (sp : sprogram V Rust) : nres (CQ.program V Rust * list nat * list gcol) :=
  match sgroup (squery_of sp) with
  | None => NErr "grouped head columns"
  | Some (cols, kp, gh) =>
      _ <-- nguard (sgrouped (shead (squery_of sp))) "no aggregate head argument" ;;;
      q <-- normalize_with sp cols (agg_positions 0 (shead (squery_of sp))) ;;;
      _ <-- nguard (match kp with
                    | [] => forallb is_caplet (skipn (List.length (scaptures (squery_of sp))) (CQ.captures (CQ.query_of q)))
                    | _ :: _ => true
                    end) "a global group (no keys) with a hoisted `if` capture" ;;;
      NOk (q, kp, gh)
  end.

End Translate.
